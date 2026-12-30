//! Statistics are public on readable articles. Only the current session can
//! create a receipt or retract its own choice.
use super::*;
use axum::extract::rejection::{FormRejection, JsonRejection, PathRejection};
use rosetta_database::reactions::{Surface, Totals, valid_emoji};

pub(super) fn api() -> Router<App> {
    let collection = get(list).post(add);
    let item = axum::routing::delete(remove);
    Router::new()
        .route("/api/comments/{id}/reactions", collection.clone())
        .route("/api/v1/comments/{id}/reactions", collection)
        .route("/api/comments/{id}/reactions/{emoji}", item.clone())
        .route("/api/v1/comments/{id}/reactions/{emoji}", item)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    emoji: String,
}

#[derive(Deserialize)]
struct Target {
    id: String,
    emoji: Option<String>,
}

type ReactionPath = std::result::Result<Path<Target>, PathRejection>;

fn parse(path: ReactionPath) -> Result<(i64, Option<String>)> {
    let Path(target) = path.map_err(|_| Failure::Invalid)?;
    Ok((
        legacy_read::integer(&target.id).ok_or(Failure::Invalid)?,
        target.emoji,
    ))
}

fn respond<T: Serialize>(
    uri: &axum::http::Uri,
    l: Lang,
    status: Status,
    result: Result<T>,
) -> Response {
    let legacy = uri.path().starts_with("/api/comments/");
    match result {
        Ok(data) if !legacy => (status, ok(data)).into_response(),
        Ok(data) => (status, Json(data)).into_response(),
        Err(e)
            if legacy
                && matches!(
                    e,
                    Failure::Unauthorized | Failure::CommentMissing | Failure::ReactionMissing
                ) =>
        {
            let (status, code) = if matches!(e, Failure::Unauthorized) {
                (Status::UNAUTHORIZED, "UNAUTHORIZED")
            } else {
                (Status::NOT_FOUND, "NOT_FOUND")
            };
            (
                status,
                Json(json!({"success":false,"error_code":code,"message":e.message(l)})),
            )
                .into_response()
        }
        Err(e) => error(e, legacy, l),
    }
}

async fn totals(s: &Service, id: i64, user: Option<&User>) -> Result<Totals> {
    s.db.comment_reactions(id, user)
        .await?
        .ok_or(Failure::CommentMissing)
}

async fn list(
    State(s): State<App>,
    uri: axum::http::Uri,
    path: ReactionPath,
    Query(q): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    let result = async {
        let (id, _) = parse(path)?;
        let user = viewer(&s, &headers).await?;
        totals(&s, id, user.as_ref()).await
    }
    .await;
    respond(
        &uri,
        public::query_language(&q, &headers),
        Status::OK,
        result,
    )
}

async fn add(
    State(s): State<App>,
    uri: axum::http::Uri,
    path: ReactionPath,
    Query(q): Query<Vec<(String, String)>>,
    headers: HeaderMap,
    body: std::result::Result<Json<Input>, JsonRejection>,
) -> Response {
    let result = async {
        let _guard = s.writes.lock().await;
        let user = s.current(&headers).await?;
        let (id, _) = parse(path)?;
        let Json(input) = body.map_err(|_| Failure::Invalid)?;
        if !valid_emoji(&input.emoji) {
            return Err(Failure::Invalid);
        }
        s.db.add_comment_reaction(id, &user, &input.emoji, Surface::Api)
            .await?
            .ok_or(Failure::CommentMissing)
    }
    .await;
    respond(
        &uri,
        public::query_language(&q, &headers),
        Status::CREATED,
        result,
    )
}

async fn retract(s: &Service, user: &User, id: i64, emoji: &str) -> Result<()> {
    if !s.db.remove_comment_reaction(id, user, emoji).await? {
        return Err(Failure::ReactionMissing);
    }
    Ok(())
}

async fn remove(
    State(s): State<App>,
    uri: axum::http::Uri,
    path: ReactionPath,
    Query(q): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    let result = async {
        let _guard = s.writes.lock().await;
        let user = s.current(&headers).await?;
        let (id, emoji) = parse(path)?;
        let emoji = emoji.ok_or(Failure::Invalid)?;
        retract(&s, &user, id, &emoji).await?;
        if uri.path().starts_with("/api/comments/") {
            Ok(json!({"success":true,"message":"表情反应已取消"}))
        } else {
            Ok(json!({"comment_id":id,"emoji":emoji}))
        }
    }
    .await;
    respond(
        &uri,
        public::query_language(&q, &headers),
        Status::OK,
        result,
    )
}

// Only an explicit, on-page selection adds a single aggregation query.
pub(super) async fn panel(
    s: &Service,
    selected: i64,
    root: Option<&Comment>,
    items: &[Comment],
    user: Option<&User>,
) -> Result<Option<Totals>> {
    if selected == 0 {
        return Ok(None);
    }
    let displayed = root.is_some_and(|c| c.id == selected)
        || items
            .iter()
            .any(|c| c.id == selected || c.replies.iter().any(|reply| reply.id == selected));
    if !displayed {
        return Ok(None);
    }
    totals(s, selected, user).await.map(Some)
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Action {
    Add,
    Remove,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReactionForm {
    id: i64,
    action: Action,
    emoji: String,
    confirm: String,
    page: u32,
    thread: Option<i64>,
}

pub(crate) async fn submit(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Path(slug): Path<String>,
    headers: HeaderMap,
    input: std::result::Result<Form<ReactionForm>, FormRejection>,
) -> Response {
    let result = async {
        let Form(form) = input.map_err(|_| Failure::Invalid)?;
        if !articles::valid_slug(&slug)
            || form.id <= 0
            || form.page == 0
            || form.thread.is_some_and(|t| t <= 0)
            || !valid_emoji(&form.emoji)
        {
            return Err(Failure::Invalid);
        }
        let _guard = s.writes.lock().await;
        let user = s.current(&headers).await?;
        let head =
            s.db.article_head(&slug)
                .await?
                .ok_or(Failure::CommentMissing)?;
        if form.confirm != history::edition(user.id, &slug, head.generation) {
            return Err(Failure::Stale);
        }
        match form.action {
            Action::Add => {
                let surface = Surface::Discussion {
                    slug: &slug,
                    generation: head.generation,
                };
                s.db.add_comment_reaction(form.id, &user, &form.emoji, surface)
                    .await?
                    .ok_or(Failure::CommentMissing)?;
            }
            Action::Remove => retract(&s, &user, form.id, &form.emoji).await?,
        }
        Ok(rosetta_web::reaction_path(
            &slug,
            form.page,
            form.thread,
            form.id,
        ))
    }
    .await;
    match result {
        Ok(path) => redirect(l, &path),
        Err(Failure::Unauthorized) => redirect(l, "/login"),
        Err(e) => history::page_error(&s, l, e),
    }
}
