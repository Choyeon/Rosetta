//! Private article directory. No author override, even for the site owner.
use super::*;
use rosetta_database::MyPost;

fn item(row: &MyPost, lang: Lang) -> serde_json::Value {
    // Never substitute the private management clock for a public row number.
    let id = match row.post_id {
        Some(id) => json!(id),
        None => json!(format!("draft:{}", row.slug)),
    };
    let category = row
        .category
        .as_ref()
        .map(|term| legacy_read::LocalizedTerm::new(term, lang));
    let published = row
        .published_at
        .as_ref()
        .map(|at| format!("{}Z", at.replace(' ', "T")));
    json!({
        "id":id,"title":row.title,"slug":row.slug,"status":row.status,"views":row.views,
        "published_at":published,"created_at":row.created_at,"category":category,
        "has_draft":row.has_draft,"scheduled_at":row.scheduled_at,
        "reading_time":row.reading_time.unwrap_or(1),"cover_image":null,"has_audio":false,
        "has_video":false,"has_embed":false,"is_password_protected":false
    })
}

pub(super) async fn list(
    State(s): State<App>,
    uri: axum::http::Uri,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    let legacy = uri.path().starts_with("/api/blog/");
    let lang = public::query_language(&query, &headers);
    let user = match s.current(&headers).await {
        Ok(user) => user,
        Err(e) => return history::error(e, legacy, lang),
    };
    let (page, size) = match legacy_read::account_window(&query, lang) {
        Ok(window) => window,
        Err(errors) => return legacy_read::invalid_parameters(legacy, lang, errors),
    };
    let list = match s.db.my_posts(&user, page, size).await {
        Ok(list) => list,
        Err(e) => return history::error(e.into(), legacy, lang),
    };
    let items: Vec<_> = list.items.iter().map(|row| item(row, lang)).collect();
    let data = json!({"items":items,"page":page,"page_size":size,
                      "total":list.total,"total_pages":list.total_pages});
    if legacy {
        Json(data).into_response()
    } else {
        ok(data).into_response()
    }
}

pub(super) async fn page(
    State(s): State<App>,
    Extension(lang): Extension<Lang>,
    Extension(user): Extension<User>,
    Query(query): Query<Vec<(String, String)>>,
) -> Response {
    let Ok(page) = legacy_read::parameter(&query, "page", 1, u32::MAX.into(), lang) else {
        return public::not_found(&s, lang);
    };
    match s.db.my_posts(&user, page, 10).await {
        Ok(list) if page > list.total_pages.max(1) => redirect(lang, "/account/posts"),
        Ok(list) => {
            Html(s.page(lang).my_posts(&list, page as u32, user.role.staff())).into_response()
        }
        Err(e) => history::page_error(&s, lang, e.into()),
    }
}
