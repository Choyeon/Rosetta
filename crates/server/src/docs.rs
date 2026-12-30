use super::*;
use rosetta_web::docs::{CATALOG, Entry, PATH};
use serde_json::Value;

pub(super) fn api() -> Router<App> {
    Router::new()
        .route("/api/docs/list", get(list))
        .route("/api/docs/{slug}", get(detail))
}

pub(super) fn routes(l: Lang) -> Router<App> {
    Router::new()
        .route(&l.path(PATH), get(index))
        .route(&l.path(&format!("{PATH}/")), get(index))
        .route(&l.path(&format!("{PATH}/{{*slug}}")), get(page))
}

fn find(slug: &str) -> Result<&'static Entry> {
    if !(2..=64).contains(&slug.len())
        || !slug.as_bytes()[0].is_ascii_lowercase()
        || !slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(Failure::Invalid);
    }
    CATALOG
        .iter()
        .find(|e| e.slug == slug)
        .ok_or(Failure::Missing)
}

async fn list() -> Json<Value> {
    let items: Vec<_> = CATALOG
        .iter()
        .enumerate()
        .map(|(i, e)| {
            json!({
                "slug":e.slug, "title":e.title, "category":e.category, "description":e.description,
                "order":i*10, "available":true
            })
        })
        .collect();
    Json(json!({"success":true,"data":{"items":items,"language":"zh-CN"}}))
}

async fn detail(Path(slug): Path<String>) -> Result<Json<Value>> {
    let e = find(&slug)?;
    Ok(Json(json!({"success":true,"data":{
        "slug":e.slug,"title":e.title,"markdown":e.markdown(),"language":"zh-CN"
    }})))
}

async fn index(State(s): State<App>, Extension(l): Extension<Lang>, _: Staff) -> Html<String> {
    Html(s.page(l).documentation(&CATALOG[0]))
}

async fn page(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    _: Staff,
    Path(slug): Path<String>,
) -> Response {
    match find(slug.split('/').next().unwrap_or_default()) {
        Ok(doc) => Html(s.page(l).documentation(doc)).into_response(),
        Err(_) => public::not_found(&s, l),
    }
}
