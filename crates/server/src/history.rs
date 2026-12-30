//! Session-only reading history. Public HTML, rankings and metadata never
//! include the list. A browser report is a separate, same-origin POST.
use super::*;
use rosetta_database::{HistoryEntry, ReadingTarget};
use sha2::{Digest, Sha256};

const PAGE: &str = "/account/history";

// This opaque comparison value prevents delayed reports after a change of
// reader or publication, even on slug and SQLite row reuse. It grants no access.
pub(super) fn edition(reader: i64, slug: &str, generation: i64) -> String {
    static SALT: OnceLock<[u8; 32]> = OnceLock::new();
    let hash = Sha256::new()
        .chain_update(SALT.get_or_init(rand::random))
        .chain_update(reader.to_be_bytes())
        .chain_update(generation.to_be_bytes())
        .chain_update(slug)
        .finalize();
    format!("{hash:x}")
}

pub(super) fn error(failure: Failure, legacy: bool, lang: Lang) -> Response {
    if legacy
        && matches!(
            failure,
            Failure::Invalid | Failure::Missing | Failure::Internal
        )
    {
        by_id::error(failure, lang)
    } else {
        failure.response_in(lang)
    }
}

pub(super) async fn record(
    State(s): State<App>,
    uri: axum::http::Uri,
    path: by_id::IdPath,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    let legacy = uri.path().starts_with("/api/blog/");
    let lang = public::query_language(&query, &headers);
    let result: Result<rosetta_database::LikeState> = async {
        let _guard = s.writes.lock().await;
        let reader = s.current(&headers).await?;
        let Path(raw) = path.map_err(|_| Failure::Invalid)?;
        let target = target(
            &s,
            &reader,
            &raw,
            legacy,
            headers.get("x-rosetta-edition").map(HeaderValue::as_bytes),
        )
        .await?;
        s.db.record_reading_with_likes(&reader, target)
            .await?
            .ok_or(Failure::Missing)
    }
    .await;
    match result {
        Err(e) => error(e, legacy, lang),
        Ok(state) if legacy => Json(
            json!({"success":true,"message":lang.text("已记录","Recorded","記録しました","已記錄"),
                    "liked":state.liked,"likes_count":state.likes_count}),
        )
        .into_response(),
        Ok(state) => {
            ok(json!({"recorded":true,"liked":state.liked,"likes_count":state.likes_count}))
                .into_response()
        }
    }
}

pub(super) async fn target<'a>(
    s: &Service,
    reader: &User,
    raw: &'a str,
    legacy: bool,
    stamp: Option<&[u8]>,
) -> Result<ReadingTarget<'a>> {
    Ok(if legacy {
        let id = legacy_read::integer(raw).ok_or(Failure::Invalid)?;
        if id <= 0 {
            return Err(Failure::Missing);
        }
        ReadingTarget::Id(id)
    } else {
        if !articles::valid_slug(raw) {
            return Err(Failure::Missing);
        }
        let generation = if let Some(stamp) = stamp {
            let head = s.db.article_head(raw).await?.ok_or(Failure::Missing)?;
            if stamp != edition(reader.id, raw, head.generation).as_bytes() {
                return Err(Failure::Stale);
            }
            Some(head.generation)
        } else {
            None
        };
        ReadingTarget::Slug(raw, generation)
    })
}

fn item(row: &HistoryEntry, lang: Lang) -> serde_json::Value {
    let category = row
        .category
        .as_ref()
        .map(|t| legacy_read::LocalizedTerm::new(t, lang));
    // Only the combined CJK/word count is materialized on Rust posts.
    let minutes = row.word_count.saturating_add(299) / 300;
    json!({"id":row.id,"viewed_at":row.viewed_at,"post":{
        "id":row.post_id,"slug":row.slug,"title":row.title,"views":row.views,
        "category":category,"cover_image":null,"reading_time":minutes.max(1),
        "has_video":false,"has_audio":false,"has_embed":false,
        "is_password_protected":false,"encryption_hint":null
    }})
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
        Err(e) => return error(e, legacy, lang),
    };
    let (page, size) = match legacy_read::account_window(&query, lang) {
        Ok(window) => window,
        Err(errors) => return legacy_read::invalid_parameters(legacy, lang, errors),
    };
    let list = match s.db.reading_history(&reader, page, size).await {
        Ok(list) => list,
        Err(e) => return error(e.into(), legacy, lang),
    };
    let rows: Vec<_> = list.items.iter().map(|row| item(row, lang)).collect();
    let data = json!({"items":rows,"total":list.total,"total_pages":list.total_pages,
                      "page":page,"page_size":size});
    if legacy {
        Json(data).into_response()
    } else {
        ok(data).into_response()
    }
}

async fn clear_for(s: &Service, headers: &HeaderMap, confirmation: Option<&str>) -> Result<()> {
    let _guard = s.writes.lock().await;
    let reader = s.current(headers).await?;
    if confirmation.is_some_and(|stamp| stamp != edition(reader.id, PAGE, reader.session_version)) {
        return Err(Failure::UserChanged);
    }
    s.db.clear_reading_history(&reader).await?;
    Ok(())
}

pub(super) async fn clear(
    State(s): State<App>,
    uri: axum::http::Uri,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    let lang = public::query_language(&query, &headers);
    let legacy = uri.path().starts_with("/api/blog/");
    match clear_for(&s, &headers, None).await {
        Err(e) => error(e, legacy, lang),
        Ok(()) if legacy => Json(json!({"success":true,"data":null,
            "message":lang.text("阅读历史已清空","Reading history cleared","閲覧履歴を削除しました","閱讀歷史已清空")
        })).into_response(),
        Ok(()) => ok(()).into_response(),
    }
}

pub(super) fn page_error(s: &Service, lang: Lang, e: Failure) -> Response {
    let status = e.details().0;
    (
        status,
        Html(s.page(lang).read_error(status.as_u16(), e.message(lang))),
    )
        .into_response()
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
    match s.db.reading_history(&reader, page, 20).await {
        Ok(list) if page > list.total_pages.max(1) => redirect(lang, PAGE),
        Ok(list) => {
            let stamp = edition(reader.id, PAGE, reader.session_version);
            Html(s.page(lang).reading_history(&list, page as u32, &stamp)).into_response()
        }
        Err(e) => page_error(&s, lang, e.into()),
    }
}

#[derive(Deserialize)]
pub(super) struct Confirmation {
    confirm: String,
}

pub(super) async fn clear_form(
    State(s): State<App>,
    Extension(lang): Extension<Lang>,
    headers: HeaderMap,
    Form(form): Form<Confirmation>,
) -> Response {
    match clear_for(&s, &headers, Some(&form.confirm)).await {
        Ok(()) => redirect(lang, PAGE),
        Err(e) => page_error(&s, lang, e),
    }
}
