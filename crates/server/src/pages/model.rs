use super::*;
use announcements::now;
use axum::extract::rejection::JsonRejection;
use rosetta_database::pages::{PageData, PageWrite, StandalonePage};
use serde_json::{Map, Value};

pub(crate) type Payload = Map<String, Value>;
pub(crate) type Body = std::result::Result<Json<Payload>, JsonRejection>;
pub(crate) type Outcome<T> = std::result::Result<T, Problem>;

pub(crate) enum Problem {
    Invalid(String),
    Missing(&'static str),
    Bad(&'static str),
    Conflict(String),
    InUse(i64),
    Service(Failure),
}

impl From<Failure> for Problem {
    fn from(value: Failure) -> Self {
        Self::Service(value)
    }
}
impl From<anyhow::Error> for Problem {
    fn from(value: anyhow::Error) -> Self {
        Self::Service(value.into())
    }
}

impl Problem {
    pub(crate) fn field(name: &str) -> Self {
        Self::Invalid(format!("body.{name}"))
    }
    pub(crate) fn status(&self) -> Status {
        match self {
            Self::Invalid(_) => Status::UNPROCESSABLE_ENTITY,
            Self::Bad(_) => Status::BAD_REQUEST,
            Self::Missing(_) => Status::NOT_FOUND,
            Self::Conflict(_) | Self::InUse(_) => Status::CONFLICT,
            Self::Service(error) => error.details().0,
        }
    }
}

impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        let status = self.status();
        let (code,message) = match self {
            Self::Invalid(field) => return legacy_read::error(Failure::Invalid, Lang::Zh,
                vec![json!({"field":field,"type":"value_error","message":"字段值无效"})]),
            Self::Bad(text) => ("BAD_REQUEST",text.to_owned()),
            Self::Missing(text) => ("NOT_FOUND",text.to_owned()),
            Self::Conflict(text) => ("CONFLICT",text),
            Self::InUse(n) => return (status,Json(json!({"success":false,"error_code":"CONFLICT",
                "message":format!("该内容类型仍被 {n} 篇文章使用，请先把它们改到其它类型"),"details":{"posts_count":n}}))).into_response(),
            Self::Service(Failure::Denied) => ("FORBIDDEN","需要管理员权限".to_owned()),
            Self::Service(Failure::Unauthorized) => ("UNAUTHORIZED","请先登录".to_owned()),
            Self::Service(e) => return e.into_response(),
        };
        (
            status,
            Json(json!({"success":false,"error_code":code,"message":message})),
        )
            .into_response()
    }
}

pub(crate) fn payload(input: Body) -> Outcome<Payload> {
    input
        .map(|Json(map)| map)
        .map_err(|_| Problem::Invalid("body".into()))
}

pub(super) fn valid_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.chars().count() <= 200
        && slug
            .chars()
            .all(|c| matches!(c,'a'..='z'|'0'..='9'|'_'|'-'|'一'..='鿿'))
        && !matches!(
            slug,
            "about"
                | "account"
                | "activity"
                | "admin"
                | "archive"
                | "authors"
                | "categories"
                | "forgot-password"
                | "friends"
                | "gallery"
                | "guestbook"
                | "login"
                | "oobe"
                | "page"
                | "posts"
                | "register"
                | "search"
                | "series"
                | "settings"
                | "sponsor"
                | "tags"
                | "wallpapers"
                | "api"
                | "assets"
                | "setup"
                | "logout"
                | "comments"
                | "media"
                | "themes"
                | "en"
                | "ja"
        )
}

pub(crate) fn api() -> Router<App> {
    Router::new()
        .route("/api/pages", get(list).post(create))
        .route("/api/pages/{slug}", get(detail).put(update).delete(remove))
        .route("/api/admin/page-trash", get(bin))
        .route("/api/admin/page-trash/{id}/restore", post(restore))
}

pub(crate) fn start_retention(state: &App) {
    let weak = Arc::downgrade(state);
    tokio::spawn(async move {
        loop {
            {
                let Some(s) = weak.upgrade() else { return };
                let _guard = s.writes.lock().await;
                if let Err(error) = s.db.prune_page_trash().await {
                    tracing::warn!(%error,"page trash cleanup failed");
                }
            }
            tokio::time::sleep(Duration::from_secs(3600)).await;
        }
    });
}

const MISSING: &str = "页面不存在";

async fn can_read_drafts(s: &Service, h: &HeaderMap) -> Result<bool> {
    Ok(activities::viewer(s, h)
        .await?
        .is_some_and(|user| user.role.staff()))
}

async fn list(
    State(s): State<App>,
    h: HeaderMap,
    Query(q): Query<Vec<(String, String)>>,
) -> Result<Response> {
    let lang = users::language(&h);
    let (page, size) = match legacy_read::account_window(&q, lang) {
        Ok(p) => p,
        Err(errors) => return Ok(legacy_read::error(Failure::Invalid, lang, errors)),
    };
    Ok(Json(
        s.db.standalone_pages(can_read_drafts(&s, &h).await?, page, size)
            .await?,
    )
    .into_response())
}

async fn detail(
    State(s): State<App>,
    h: HeaderMap,
    Path(slug): Path<String>,
) -> Outcome<Json<StandalonePage>> {
    let staff = can_read_drafts(&s, &h).await?;
    let row =
        s.db.standalone_page(&slug, staff)
            .await?
            .ok_or(Problem::Missing(MISSING))?;
    Ok(Json(row))
}

fn id(raw: &str) -> Outcome<i64> {
    legacy_read::integer(raw).ok_or_else(|| Problem::Invalid("path.page_id".into()))
}

pub(super) enum Change {
    Save {
        id: Option<i64>,
        patch: Payload,
        form: bool,
    },
    Delete(i64),
    Restore(i64),
}

fn validate(mut patch: Payload, prior: Option<&StandalonePage>, form: bool) -> Outcome<PageData> {
    for key in patch.keys() {
        if !matches!(key.as_str(), "title" | "slug" | "content" | "status") {
            return Err(Problem::field(key));
        }
    }
    if let Some(row) = prior {
        for (name, map) in [("title", &row.data.title), ("content", &row.data.content)] {
            if form && let Some(Value::Object(fields)) = patch.get_mut(name) {
                for (key, value) in map {
                    fields.entry(key).or_insert_with(|| json!(value));
                }
            }
            patch.entry(name).or_insert_with(|| json!(map));
        }
        patch.entry("slug").or_insert_with(|| json!(row.data.slug));
        patch
            .entry("status")
            .or_insert_with(|| json!(row.data.status));
    }
    if !patch
        .get("slug")
        .and_then(Value::as_str)
        .is_some_and(valid_slug)
    {
        return Err(Problem::field("slug"));
    }
    for name in ["title", "content"] {
        if !patch
            .get(name)
            .and_then(Value::as_object)
            .is_some_and(|v| v.values().all(Value::is_string))
        {
            return Err(Problem::field(name));
        }
    }
    if patch
        .get("status")
        .is_some_and(|s| s != "draft" && s != "published")
    {
        return Err(Problem::field("status"));
    }
    serde_json::from_value(Value::Object(patch)).map_err(|_| Problem::Invalid("body".into()))
}

pub(super) async fn change(
    s: &Service,
    actor: Staff,
    h: &HeaderMap,
    op: Change,
    revision: Option<i64>,
) -> Outcome<Value> {
    let _guard = s.active_staff_lock(actor, h).await?;
    let now = now()?;
    let result = match op {
        Change::Save { id, patch, form } => {
            let prior = if let Some(id) = id {
                Some(
                    s.db.page_by_id(id)
                        .await?
                        .ok_or(Problem::Missing(MISSING))?,
                )
            } else {
                None
            };
            let data = validate(patch, prior.as_ref(), form)?;
            let expected = prior.map(|row| (row.id, revision.unwrap_or(row.revision)));
            match s.db.save_page(&data, expected, &now).await? {
                PageWrite::Saved(row) => json!(row),
                PageWrite::Occupied => return Err(Problem::Bad("页面别名已存在")),
                PageWrite::Missing => {
                    return Err(Problem::Conflict("页面已变更，请刷新后重试".into()));
                }
            }
        }
        Change::Delete(id) => {
            if let Some(rev) = revision
                && s.db
                    .page_by_id(id)
                    .await?
                    .is_some_and(|p| p.revision != rev)
            {
                return Err(Problem::Conflict("页面已变更，请刷新后重试".into()));
            }
            s.db.trash_page(id, actor.id, &now)
                .await?
                .ok_or(Problem::Missing(MISSING))?;
            json!({"success":true,"message":"页面已移入回收站"})
        }
        Change::Restore(id) => match s.db.restore_page(id, &now).await? {
            PageWrite::Saved(row) => json!(row),
            PageWrite::Occupied => return Err(Problem::Bad("页面 slug 已被使用，无法恢复")),
            PageWrite::Missing => return Err(Problem::Missing("回收站项目不存在")),
        },
    };
    s.changed();
    Ok(result)
}

async fn create(
    State(s): State<App>,
    a: Result<Staff>,
    h: HeaderMap,
    input: Body,
) -> Outcome<(Status, Json<Value>)> {
    let a = a?;
    let op = Change::Save {
        id: None,
        patch: payload(input)?,
        form: false,
    };
    Ok((Status::CREATED, Json(change(&s, a, &h, op, None).await?)))
}
async fn update(
    State(s): State<App>,
    a: Result<Staff>,
    h: HeaderMap,
    Path(raw): Path<String>,
    input: Body,
) -> Outcome<Json<Value>> {
    let a = a?;
    let op = Change::Save {
        id: Some(id(&raw)?),
        patch: payload(input)?,
        form: false,
    };
    Ok(Json(change(&s, a, &h, op, None).await?))
}
async fn remove(
    State(s): State<App>,
    a: Result<Staff>,
    h: HeaderMap,
    Path(raw): Path<String>,
) -> Outcome<Json<Value>> {
    let a = a?;
    Ok(Json(
        change(&s, a, &h, Change::Delete(id(&raw)?), None).await?,
    ))
}
async fn bin(
    State(s): State<App>,
    a: Result<Staff>,
    h: HeaderMap,
    Query(q): Query<Vec<(String, String)>>,
) -> Outcome<Response> {
    a?;
    let lang = users::language(&h);
    let (page, size) = match legacy_read::account_window(&q, lang) {
        Ok(p) => p,
        Err(errors) => return Ok(legacy_read::error(Failure::Invalid, lang, errors)),
    };
    Ok(Json(
        s.db.deleted_pages(size, (page - 1).saturating_mul(size))
            .await?,
    )
    .into_response())
}
async fn restore(
    State(s): State<App>,
    a: Result<Staff>,
    h: HeaderMap,
    Path(id): Path<i64>,
) -> Outcome<Json<Value>> {
    let a = a?;
    Ok(Json(change(&s, a, &h, Change::Restore(id), None).await?))
}
