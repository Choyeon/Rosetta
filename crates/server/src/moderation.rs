//! Cross-author staff queue. The compatibility endpoints and native forms
//! share one write path and cannot mutate a recycled comment.
use super::*;
use axum::extract::OriginalUri;
use rosetta_database::{
    CommentPage,
    moderation::{Action, Entry, Outcome, Patch, Refusal, Status as CommentStatus},
};
use rosetta_web::{MODERATION, ModerationView, list_path};
use serde_json::Value;
mod reports;

pub(super) fn api() -> Router<App> {
    let mut routes = Router::new()
        .route("/", get(list))
        .route("/reports", get(reports::list))
        .route("/reports/{id}", axum::routing::patch(reports::update))
        .route("/batch", post(batch))
        .route("/{id}", axum::routing::patch(update).delete(remove));
    for (path, status) in [
        ("/{id}/approve", CommentStatus::Approved),
        ("/{id}/reject", CommentStatus::Rejected),
        ("/{id}/spam", CommentStatus::Spam),
    ] {
        routes = routes.route(path, post(update).layer(Extension(status)));
    }
    routes
}

fn item(row: &Entry) -> Value {
    let user = row.username.as_ref().map(|username| {
        json!({
            "id":row.user_id,"username":username,"is_active":row.enabled,"is_staff":row.staff
        })
    });
    json!({
        "id":row.id,"version":row.version,"author_name":row.author_name,"author_website":row.author_website,
        "user_id":row.user_id,"user_ref":user,"post_id":row.post_id,
        "post_ref":{"id":row.post_id,"slug":row.slug,"title":row.title,"visible":row.visible},
        "status":row.status,"active":row.status==CommentStatus::Approved,
        "content":row.content,"is_pinned":row.is_pinned,
        "created_at":row.created_at,"updated_at":row.updated_at,
        "reported_at":row.reported_at,"parent_id":row.parent_id,
        "parent_ref":row.parent_id.map(|id|json!({"id":id,"author_name":row.parent_name})),
        "likes_count":row.likes_count,"reply_total":row.reply_total,"replies":[]
    })
}

fn respond(uri: &OriginalUri, l: Lang, result: Result<Value>) -> Response {
    let legacy = uri.0.path().starts_with("/api/admin/");
    match result {
        Ok(v) if legacy => Json(v).into_response(),
        Ok(v) => ok(v).into_response(),
        Err(Failure::Invalid) if legacy => legacy_read::error(Failure::Invalid, l, Vec::new()),
        Err(e) => history::error(e, legacy, l),
    }
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Browse {
    status: String,
    keyword: String,
    page: Option<u32>,
    page_size: Option<u32>,
    reported_only: bool,
    lang: Option<String>,
}

type Filters = std::result::Result<Query<Browse>, axum::extract::rejection::QueryRejection>;

struct Queue {
    reported_only: bool,
    status: Option<CommentStatus>,
    keyword: String,
    page: u32,
    size: u32,
}

impl Queue {
    fn parse(query: Filters, default_size: u32) -> Result<Self> {
        let Query(q) = query.map_err(|_| Failure::Invalid)?;
        let page = q.page.unwrap_or(1);
        let size = q.page_size.unwrap_or(default_size);
        if page == 0
            || !(1..=100).contains(&size)
            || q.keyword.chars().count() > 256
            || q.keyword.chars().any(char::is_control)
        {
            return Err(Failure::Invalid);
        }
        let status = match q.status.as_str() {
            "all" | "" => None,
            key => Some(
                CommentStatus::ALL
                    .into_iter()
                    .find(|s| s.key() == key)
                    .ok_or(Failure::Invalid)?,
            ),
        };
        Ok(Self {
            page,
            size,
            status,
            keyword: q.keyword.trim().to_owned(),
            reported_only: q.reported_only,
        })
    }

    async fn read(&self, s: &Service, actor: &User) -> Result<CommentPage<Entry>> {
        s.db.filtered_comments(
            actor,
            self.status,
            &self.keyword,
            self.reported_only,
            self.page.into(),
            self.size.into(),
        )
        .await?
        .ok_or(Failure::Unauthorized)
    }

    fn path(&self) -> String {
        rosetta_web::moderation_path(
            self.status,
            &self.keyword,
            self.size.into(),
            self.reported_only,
        )
    }
}

async fn reviewer(s: &Service, h: &HeaderMap) -> Result<User> {
    let user = s.current(h).await?;
    if !user.role.staff() {
        return Err(Failure::Denied);
    }
    Ok(user)
}

async fn list(
    State(s): State<App>,
    uri: OriginalUri,
    headers: HeaderMap,
    query: Filters,
) -> Response {
    let lang = public::detail_language(
        query.as_ref().ok().and_then(|q| q.lang.as_deref()),
        &headers,
    );
    let result = async {
        let actor = reviewer(&s, &headers).await?;
        let list = Queue::parse(query, 20)?.read(&s, &actor).await?;
        let items = list.items.iter().map(item).collect::<Vec<_>>();
        Ok(json!({
            "items": items,
            "page": list.page, "page_size": list.page_size,
            "total": list.total, "total_pages": list.total_pages
        }))
    }
    .await;
    respond(&uri, lang, result)
}

async fn apply(s: &Service, actor: &User, id: i64, patch: Patch) -> Result<Entry> {
    let _guard = s.writes.lock().await;
    s.db.moderate_comment(actor, id, patch)
        .await?
        .map_err(refusal)
}

pub(super) fn refusal(e: Refusal) -> Failure {
    match e {
        Refusal::Invalid => Failure::Invalid,
        Refusal::Missing => Failure::CommentMissing,
        Refusal::Stale => Failure::CommentChanged,
        Refusal::Denied => Failure::Unauthorized,
    }
}

async fn decide(
    s: &Service,
    actor: &User,
    action: Action,
    ids: &[i64],
    versions: Option<&[i64]>,
) -> Result<Outcome> {
    let _guard = s.writes.lock().await;
    s.db.decide_comments(actor, action, ids, versions)
        .await?
        .map_err(refusal)
}

async fn delete_one(s: &Service, actor: &User, id: i64, version: Option<i64>) -> Result<i64> {
    let result = decide(
        s,
        actor,
        Action::Delete,
        &[id],
        version.as_ref().map(std::slice::from_ref),
    )
    .await?;
    result
        .trash_ids
        .first()
        .copied()
        .ok_or(Failure::CommentMissing)
}

// Missing versions select legacy semantics. Explicit null never does.
fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Batch {
    ids: Vec<i64>,
    action: Action,
    #[serde(default, deserialize_with = "present")]
    versions: Option<Vec<i64>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Removal {
    #[serde(default, deserialize_with = "present")]
    version: Option<i64>,
}

pub(super) fn removal(
    raw: &str,
    params: &[(String, String)],
    body: &[u8],
    headers: &HeaderMap,
) -> Result<(i64, Option<i64>)> {
    if params.iter().any(|(key, _)| key != "lang") {
        return Err(Failure::Invalid);
    }
    let id = legacy_read::integer(raw).ok_or(Failure::Invalid)?;
    let version = if body.is_empty() {
        None
    } else {
        parse_object::<Removal>(body, headers)?.version
    };
    Ok((id, version))
}

async fn remove(
    State(s): State<App>,
    uri: OriginalUri,
    Path(raw): Path<String>,
    headers: HeaderMap,
    Query(params): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Response {
    let result = async {
        let actor = reviewer(&s, &headers).await?;
        let (id, version) = removal(&raw, &params, &body, &headers)?;
        let trash_id = delete_one(&s, &actor, id, version).await?;
        if uri.0.path().starts_with("/api/admin/") {
            Ok(json!({"success":true,"message":"评论已移入回收站"}))
        } else {
            Ok(json!({"id":id,"trash_id":trash_id}))
        }
    }
    .await;
    respond(&uri, public::query_language(&params, &headers), result)
}

async fn batch(
    State(s): State<App>,
    uri: OriginalUri,
    headers: HeaderMap,
    Query(params): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Response {
    let result = async {
        let actor = reviewer(&s, &headers).await?;
        if params.iter().any(|(key, _)| key != "lang") {
            return Err(Failure::Invalid);
        }
        let input: Batch = parse_object(&body, &headers)?;
        let result = decide(
            &s,
            &actor,
            input.action,
            &input.ids,
            input.versions.as_deref(),
        )
        .await?;
        if uri.0.path().starts_with("/api/admin/") {
            Ok(json!({"success":true,"message":format!("已处理 {} 条",result.processed)}))
        } else {
            Ok(json!(result))
        }
    }
    .await;
    respond(&uri, public::query_language(&params, &headers), result)
}

pub(super) fn parse_object<T: serde::de::DeserializeOwned>(
    body: &[u8],
    headers: &HeaderMap,
) -> Result<T> {
    if !headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(';').next())
        .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("application/json"))
    {
        return Err(Failure::Invalid);
    }
    // Serde also accepts positional sequences for structs. Only named
    // fields are meaningful for a partial update.
    if !body.trim_ascii_start().starts_with(b"{") {
        return Err(Failure::Invalid);
    }
    serde_json::from_slice(body).map_err(|_| Failure::Invalid)
}

fn parse_patch(
    action: Option<Extension<CommentStatus>>,
    body: &[u8],
    headers: &HeaderMap,
) -> Result<Patch> {
    if body.is_empty()
        && let Some(Extension(status)) = action
    {
        return Ok(Patch {
            status: Some(status),
            ..Patch::default()
        });
    }
    let mut patch: Patch = parse_object(body, headers)?;
    if let Some(Extension(status)) = action {
        if patch.status.is_some()
            || patch.active.is_some()
            || patch.content.is_some()
            || patch.is_pinned.is_some()
        {
            return Err(Failure::Invalid);
        }
        patch.status = Some(status);
    }
    Ok(patch)
}

async fn update(
    State(s): State<App>,
    uri: OriginalUri,
    Path(raw): Path<String>,
    headers: HeaderMap,
    action: Option<Extension<CommentStatus>>,
    Query(params): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Response {
    let result = async {
        let actor = reviewer(&s, &headers).await?;
        if params.iter().any(|(key, _)| key != "lang") {
            return Err(Failure::Invalid);
        }
        let id = legacy_read::integer(&raw).ok_or(Failure::Invalid)?;
        let patch = parse_patch(action, &body, &headers)?;
        Ok(item(&apply(&s, &actor, id, patch).await?))
    }
    .await;
    respond(&uri, public::query_language(&params, &headers), result)
}

pub(super) fn routes(l: Lang) -> Router<App> {
    Router::new()
        .route(
            &l.path(rosetta_web::REPORTS),
            get(reports::page).post(reports::submit),
        )
        .route(&l.path(MODERATION), get(page).post(submit))
        .route(&l.path(&format!("{MODERATION}/batch")), post(batch_submit))
}

async fn page(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Extension(actor): Extension<User>,
    query: Filters,
) -> Response {
    let Ok(q) = Queue::parse(query, 10) else {
        return public::not_found(&s, l);
    };
    let path = q.path();
    match q.read(&s, &actor).await {
        Ok(list) if i64::from(q.page) > list.total_pages.max(1) => {
            redirect(l, &list_path(&path, list.total_pages.max(1) as u32))
        }
        Ok(list) => Html(s.page(l).moderation(ModerationView {
            list: &list,
            status: q.status,
            keyword: &q.keyword,
            reported_only: q.reported_only,
            path: &path,
            reviewer: actor.id,
        }))
        .into_response(),
        Err(e) => history::page_error(&s, l, e),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    id: i64,
    reviewer: i64,
    version: i64,
    action: String,
    content: Option<String>,
}

impl Decision {
    fn patch(self) -> Result<Patch> {
        let mut patch = Patch {
            version: Some(self.version),
            ..Patch::default()
        };
        match self.action.as_str() {
            "pin" | "unpin" => patch.is_pinned = Some(self.action == "pin"),
            "edit" => patch.content = Some(self.content.ok_or(Failure::Invalid)?),
            key => {
                patch.status = Some(
                    CommentStatus::ALL
                        .into_iter()
                        .find(|s| s.key() == key)
                        .ok_or(Failure::Invalid)?,
                )
            }
        }
        Ok(patch)
    }
}

async fn submit(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Extension(actor): Extension<User>,
    query: Filters,
    input: std::result::Result<Form<Decision>, axum::extract::rejection::FormRejection>,
) -> Response {
    let q = match Queue::parse(query, 10) {
        Ok(q) => q,
        Err(e) => return history::page_error(&s, l, e),
    };
    let path = list_path(&q.path(), q.page);
    let result = async {
        let Form(d) = input.map_err(|_| Failure::Invalid)?;
        if d.reviewer != actor.id {
            return Err(Failure::CommentChanged);
        }
        if d.action == "delete" && d.content.is_none() {
            delete_one(&s, &actor, d.id, Some(d.version)).await?;
        } else {
            apply(&s, &actor, d.id, d.patch()?).await?;
        }
        Ok(())
    }
    .await;
    form_response(&s, l, &path, result)
}

fn form_response(s: &Service, l: Lang, path: &str, result: Result<()>) -> Response {
    match result {
        Ok(()) => redirect(l, path),
        Err(e) => (
            e.details().0,
            Html(s.page(l).moderation_error(path, e.message(l))),
        )
            .into_response(),
    }
}

type Selection =
    std::result::Result<Form<Vec<(String, String)>>, axum::extract::rejection::FormRejection>;

async fn batch_submit(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Extension(actor): Extension<User>,
    query: Filters,
    input: Selection,
) -> Response {
    let q = match Queue::parse(query, 10) {
        Ok(q) => q,
        Err(e) => return history::page_error(&s, l, e),
    };
    let result = async {
        let Form(fields) = input.map_err(|_| Failure::Invalid)?;
        let mut reviewer = None;
        let mut action = None;
        let mut ids = Vec::new();
        let mut versions = Vec::new();
        for (name, value) in fields {
            match name.as_str() {
                "reviewer" if reviewer.is_none() => {
                    reviewer = Some(value.parse::<i64>().map_err(|_| Failure::Invalid)?)
                }
                "action" if action.is_none() => {
                    action = Some(match value.as_str() {
                        "approve" => Action::Approve,
                        "reject" => Action::Reject,
                        "spam" => Action::Spam,
                        "delete" => Action::Delete,
                        _ => return Err(Failure::Invalid),
                    })
                }
                "selected" if ids.len() < 100 => {
                    let (id, version) = value.split_once(':').ok_or(Failure::Invalid)?;
                    ids.push(id.parse().map_err(|_| Failure::Invalid)?);
                    versions.push(version.parse().map_err(|_| Failure::Invalid)?);
                }
                _ => return Err(Failure::Invalid),
            }
        }
        if reviewer != Some(actor.id) {
            return Err(Failure::CommentChanged);
        }
        if ids.is_empty() {
            return Err(Failure::NoCommentsSelected);
        }
        decide(
            &s,
            &actor,
            action.ok_or(Failure::Invalid)?,
            &ids,
            Some(&versions),
        )
        .await?;
        Ok(())
    }
    .await;
    form_response(&s, l, &list_path(&q.path(), q.page), result)
}
