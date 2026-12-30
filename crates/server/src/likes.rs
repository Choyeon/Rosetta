//! Private reader actions. Public article responses carry only the aggregate.
use super::*;
use rosetta_database::{LikeAction, LikeState};

const PAGE: &str = "/account/likes";

async fn change(
    s: &Service,
    headers: &HeaderMap,
    path: by_id::IdPath,
    legacy: bool,
    form: Option<&Submission>,
) -> Result<LikeState> {
    let _guard = s.writes.lock().await;
    let user = s.current(headers).await?;
    let Path(raw) = path.map_err(|_| Failure::Invalid)?;
    let (stamp, action) = match form {
        Some(f) => (Some(f.confirm.as_bytes()), LikeAction::Set(f.liked)),
        None => (
            headers.get("x-rosetta-edition").map(HeaderValue::as_bytes),
            LikeAction::Toggle,
        ),
    };
    let target = history::target(s, &user, &raw, legacy, stamp).await?;
    s.db.change_like(&user, target, action)
        .await?
        .ok_or(Failure::Missing)
}

pub(super) async fn toggle(
    State(s): State<App>,
    uri: axum::http::Uri,
    path: by_id::IdPath,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    let legacy = uri.path().starts_with("/api/blog/");
    let lang = public::query_language(&query, &headers);
    match change(&s, &headers, path, legacy, None).await {
        Err(e) => history::error(e, legacy, lang),
        Ok(state) if legacy => {
            let message = if state.liked {
                lang.text("点赞成功", "Liked", "いいねしました", "按讚成功")
            } else {
                lang.text(
                    "已取消点赞",
                    "Like removed",
                    "いいねを取り消しました",
                    "已取消按讚",
                )
            };
            Json(json!({"success":true,"message":message,"liked":state.liked,"likes_count":state.likes_count})).into_response()
        }
        Ok(state) => ok(state).into_response(),
    }
}

pub(super) async fn list(
    State(s): State<App>,
    uri: axum::http::Uri,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    let legacy = uri.path().starts_with("/api/blog/");
    let lang = public::query_language(&query, &headers);
    let reader = match s.current(&headers).await {
        Ok(user) => user,
        Err(e) => return history::error(e, legacy, lang),
    };
    let (page, size) = match legacy_read::account_window(&query, lang) {
        Ok(window) => window,
        Err(errors) => return legacy_read::invalid_parameters(legacy, lang, errors),
    };
    let list = match s.db.liked_posts(&reader, page, size).await {
        Ok(list) => list,
        Err(e) => return history::error(e.into(), legacy, lang),
    };
    let cards: Vec<_> = list
        .items
        .iter()
        .map(|row| recommended::card(row, lang))
        .collect();
    let data = json!({"items":cards,"total":list.total,"page":page,"page_size":size,"total_pages":list.total_pages});
    if legacy {
        Json(data).into_response()
    } else {
        ok(data).into_response()
    }
}

pub(super) async fn page(
    State(s): State<App>,
    Extension(lang): Extension<Lang>,
    Extension(reader): Extension<User>,
    Query(query): Query<Vec<(String, String)>>,
) -> Response {
    let Ok(page) = legacy_read::parameter(&query, "page", 1, u32::MAX.into(), lang) else {
        return public::not_found(&s, lang);
    };
    match s.db.liked_posts(&reader, page, 20).await {
        Ok(list) if page > list.total_pages.max(1) => redirect(lang, PAGE),
        Ok(list) => Html(s.page(lang).liked_posts(&list, page as u32, |p| {
            history::edition(reader.id, &p.slug, p.generation)
        }))
        .into_response(),
        Err(e) => history::page_error(&s, lang, e.into()),
    }
}

#[derive(Deserialize)]
pub(super) struct Submission {
    slug: String,
    confirm: String,
    liked: bool,
    page: Option<u32>,
}

pub(super) async fn submit(
    State(s): State<App>,
    Extension(lang): Extension<Lang>,
    headers: HeaderMap,
    Form(form): Form<Submission>,
) -> Response {
    let path = Ok(Path(form.slug.clone()));
    match change(&s, &headers, path, false, Some(&form)).await {
        Err(e) => history::page_error(&s, lang, e),
        Ok(state)
            if headers
                .get(header::ACCEPT)
                .is_some_and(|h| h == "application/json") =>
        {
            ok(json!({"liked":state.liked,"count":rosetta_web::like_count(lang,state.likes_count)}))
                .into_response()
        }
        Ok(_) => match form.page {
            Some(0 | 1) => redirect(lang, PAGE),
            Some(n) => redirect(lang, &format!("{PAGE}?page={n}")),
            None => redirect(lang, &rosetta_web::article_path(&form.slug)),
        },
    }
}
