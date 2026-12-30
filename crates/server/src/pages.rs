use super::*;
use axum::extract::OriginalUri;
use rosetta_web::pages::{PATH, page_path};

mod about_editor;
pub(super) mod model;
mod panel;
mod preferences;
mod search;
mod site;
mod translation;
mod wallpapers;
pub(super) use model::{api, start_retention};

pub(super) fn routes(l: Lang) -> Router<App> {
    Router::new()
        .merge(site::routes(l))
        .route(&l.path("/about"), get(about))
        .route(
            &l.path(rosetta_web::pages::WALLPAPERS),
            get(wallpapers::show),
        )
        .route(
            &l.path(rosetta_web::pages::ABOUT_EDITOR),
            get(about_editor::show).post(about_editor::save),
        )
        .route(&l.path("/search"), get(search::show))
        .route(
            &l.path(rosetta_web::pages::TRANSLATE),
            get(translation::show).post(translation::preview),
        )
        .route(
            &l.path("/settings"),
            get(preferences::show).post(preferences::save),
        )
        .route(&l.path("/settings/palette.css"), get(preferences::palette))
        .route(&l.path("/page/{slug}"), get(alias))
        .route(&l.path("/{slug}"), get(document))
        .route(&l.path(PATH), get(panel::manage).post(panel::submit))
}

async fn document(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Path(slug): Path<String>,
    OriginalUri(uri): OriginalUri,
) -> Result<Response> {
    if !model::valid_slug(&slug) {
        return Ok(public::not_found(&s, l));
    }
    if let Some(row) = s.db.standalone_page(&slug, false).await? {
        return Ok(Html(s.page(l).standalone(&row)).into_response());
    }
    // Old links sometimes lack /posts/. Only redirect to a public article,
    // after checking for a published standalone page with the same slug.
    if articles::valid_slug(&slug) && s.db.post(&slug).await?.is_some() {
        return Ok(permanent(l.path(&rosetta_web::article_path(&slug)), &uri));
    }
    Ok(public::not_found(&s, l))
}

async fn about(State(s): State<App>, Extension(l): Extension<Lang>) -> Result<Html<String>> {
    let (body, description) = s.db.about_content().await?;
    Ok(Html(s.page(l).about(
        &body,
        &description,
        wallpapers::enabled(&s).await?,
    )))
}

// Only redirect to installed local routes. Unmapped slugs must never turn
// into arbitrary redirect destinations or successful empty documents.
async fn alias(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Path(slug): Path<String>,
    OriginalUri(uri): OriginalUri,
) -> Result<Response> {
    let slug = slug.to_ascii_lowercase();
    if !matches!(
        slug.as_str(),
        "about"
            | "friends"
            | "search"
            | "settings"
            | "sponsor"
            | "gallery"
            | "wallpapers"
            | "posts"
            | "login"
            | "account"
            | "admin"
            | "archive"
            | "authors"
            | "tags"
            | "categories"
            | "series"
            | "activity"
    ) && (!model::valid_slug(&slug) || s.db.standalone_page(&slug, false).await?.is_none())
    {
        return Ok(public::not_found(&s, l));
    }
    Ok(permanent(l.path(&page_path(&slug)), &uri))
}

fn permanent(mut target: String, uri: &axum::http::Uri) -> Response {
    if let Some(query) = uri.query() {
        target.push('?');
        target.push_str(query);
    }
    (
        Status::MOVED_PERMANENTLY,
        [
            (header::LOCATION, target),
            (header::CACHE_CONTROL, "no-store".to_owned()),
        ],
    )
        .into_response()
}
