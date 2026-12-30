//! A staff write is bound to the current publication. Closing never hides
//! existing comments and does not affect reports, likes or moderation.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Setting {
    allow_comments: bool,
    confirm: Option<String>,
}

async fn apply(
    s: &Service,
    headers: &HeaderMap,
    slug: &str,
    input: Setting,
    form: bool,
) -> Result<()> {
    let _guard = s.writes.lock().await;
    let actor = s.current(headers).await?;
    if !actor.role.staff() {
        return Err(Failure::Denied);
    }
    if !articles::valid_slug(slug) {
        return Err(Failure::Missing);
    }
    let head = s.db.article_head(slug).await?.ok_or(Failure::Missing)?;
    if form || input.confirm.is_some() {
        let expected = history::edition(actor.id, slug, head.generation);
        if input.confirm.as_deref() != Some(&expected) {
            return Err(Failure::Stale);
        }
    }
    if !s
        .db
        .set_comments_allowed(&actor, slug, head.generation, input.allow_comments)
        .await?
    {
        return Err(Failure::Stale);
    }
    s.changed();
    Ok(())
}

pub(super) async fn update(
    State(s): State<App>,
    Path(slug): Path<String>,
    headers: HeaderMap,
    Json(input): Json<Setting>,
) -> Response {
    let allow = input.allow_comments;
    match apply(&s, &headers, &slug, input, false).await {
        Err(e) => e.response_in(users::language(&headers)),
        Ok(()) => ok(json!({"allow_comments":allow})).into_response(),
    }
}

pub(crate) async fn submit(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Path(slug): Path<String>,
    headers: HeaderMap,
    Form(input): Form<Setting>,
) -> Response {
    match apply(&s, &headers, &slug, input, true).await {
        Err(e) => history::page_error(&s, l, e),
        Ok(()) => redirect(l, &format!("/comments/{slug}")),
    }
}
