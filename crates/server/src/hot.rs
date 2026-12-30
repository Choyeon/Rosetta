//! The ranking has a dedicated v1 path so that editing and fetching a post
//! literally named "hot" still use the normal article API.
use super::*;

pub(super) async fn article(
    state: State<App>,
    lang: Extension<Lang>,
    headers: HeaderMap,
    method: Method,
) -> Response {
    public::detail(state, lang, Path("hot".into()), headers, method).await
}

pub(super) async fn legacy_article(
    State(s): State<App>,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    let lang = public::query_language(&query, &headers);
    public::ArticleView::Legacy
        .respond(&s, lang, "hot".into(), &headers, Method::GET)
        .await
}

pub(super) async fn fetch(
    State(s): State<App>,
    uri: axum::http::Uri,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    let legacy = uri.path().starts_with("/api/blog/");
    let lang = public::query_language(&query, &headers);
    let params = [
        legacy_read::parameter(&query, "limit", 10, 50, lang),
        legacy_read::parameter(&query, "days", 30, 365, lang),
    ];
    let [Ok(limit), Ok(days)] = params else {
        let errors = params
            .into_iter()
            .filter_map(std::result::Result::err)
            .collect();
        return legacy_read::invalid_parameters(legacy, lang, errors);
    };
    match s.db.hot_posts(limit as u8, days as u16).await {
        Ok(list) if legacy => Json(list.posts).into_response(),
        Ok(list) => ok(list.posts).into_response(),
        Err(e) if legacy => legacy_read::error(Failure::from(e), lang, vec![]),
        Err(e) => Failure::from(e).response_in(lang),
    }
}

fn period<'a>(query: &'a [(String, String)], key: &str, default: &'a str) -> Option<&'a str> {
    let value = query
        .iter()
        .rev()
        .find(|(k, _)| k == key)
        .map_or(default, |(_, v)| v.as_str());
    matches!(value, "day" | "week" | "month" | "all").then_some(value)
}

pub(super) async fn ranking(
    State(s): State<App>,
    uri: axum::http::Uri,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    let legacy = uri.path().starts_with("/api/ranking/");
    let lang = public::query_language(&query, &headers);
    let period = period(&query, "period", "week");
    let limit = legacy_read::parameter(&query, "limit", 10, 50, lang);
    let (Some(period), Ok(limit)) = (period, &limit) else {
        let mut errors = Vec::new();
        if period.is_none() {
            errors.push(
                json!({"field":"query.period","type":"literal_error","message":lang.text(
                "请选择 day、week、month 或 all。","Choose day, week, month or all.",
                "day、week、month、all から選んでください。","請選擇 day、week、month 或 all。")}),
            );
        }
        errors.extend(limit.err());
        return legacy_read::invalid_parameters(legacy, lang, errors);
    };
    let list = match s.db.ranked_posts(*limit as u8).await {
        Ok(list) => list,
        Err(e) if legacy => return legacy_read::error(e.into(), lang, vec![]),
        Err(e) => return Failure::from(e).response_in(lang),
    };
    let items:Vec<_>=list.posts.iter().map(|p|json!({
        "id":p.id,"slug":p.slug,"title":{"zh":p.title},"cover_image":null,
        "views":p.views,"recent_views":null,"likes_count":p.likes_count,"comments_count":p.comments_count,
        "score":p.score(),"published_at":format!("{}Z",p.published_at.replace(' ',"T")),
        "created_at":p.created_at,"reading_time":(p.word_count.saturating_add(299)/300).max(1),
        "has_audio":false,"has_video":false,"has_embed":false,"is_password_protected":false
    })).collect();
    let data = json!({"period":period,"items":items});
    if legacy {
        Json(data).into_response()
    } else {
        ok(data).into_response()
    }
}

pub(super) async fn page(
    State(s): State<App>,
    Extension(lang): Extension<Lang>,
    Query(query): Query<Vec<(String, String)>>,
) -> Response {
    let rank = period(&query, "rank", "");
    let list = if rank.is_some() {
        s.db.ranked_posts(18).await
    } else {
        s.db.hot_posts(18, 30).await
    };
    match list {
        Ok(list) => Html(s.page(lang).hot(&list, rank)).into_response(),
        Err(e) => (
            Status::INTERNAL_SERVER_ERROR,
            Html(s.page(lang).read_error(500, Failure::from(e).message(lang))),
        )
            .into_response(),
    }
}
