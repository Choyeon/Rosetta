//! Explicit row-number lookup for the legacy article API. No slug fallback,
//! management key, privileged view or reusable representation.
use super::*;
use axum::extract::rejection::PathRejection;
use legacy_read::LocalizedTerm;
use rosetta_database::{NumberedPost, PostAuthor};

pub(super) type IdPath = std::result::Result<Path<String>, PathRejection>;

pub(super) fn error(failure: Failure, lang: Lang) -> Response {
    let errors = if matches!(failure, Failure::Invalid) {
        vec![json!({
            "field":"path.post_id", "type":"int_parsing",
            "message":lang.text(
                "文章编号必须是整数。",
                "Input should be a valid integer, unable to parse string as an integer",
                "記事番号は整数で指定してください。",
                "文章編號必須是整數。"
            )
        })]
    } else {
        Vec::new()
    };
    legacy_read::error(failure, lang, errors)
}

#[derive(Serialize)]
struct Detail<'a> {
    allow_comments: bool,
    likes_count: i64,
    id: i64,
    slug: String,
    title: String,
    content: String,
    excerpt: String,
    published_at: String,
    category: Option<LocalizedTerm<'a>>,
    tags: Vec<LocalizedTerm<'a>>,
    author: Option<PostAuthor>,
    is_pinned: bool,
    word_count: i64,
    status: &'static str,
    visibility: &'static str,
    post_type: &'static str,
    is_password_protected: bool,
    encryption_hint: Option<&'static str>,
}

fn detail(id: i64, article: NumberedPost, lang: Lang) -> Response {
    let post = article.post;
    let localize = |term| LocalizedTerm::new(term, lang);
    Json(Detail {
        allow_comments: article.allow_comments,
        likes_count: article.likes_count,
        id,
        slug: post.slug,
        title: post.title,
        content: post.body,
        excerpt: article.excerpt,
        published_at: post.published_at,
        category: post.category.as_ref().map(localize),
        tags: post.tags.iter().map(localize).collect(),
        author: article.author,
        is_pinned: post.is_pinned,
        word_count: post.word_count,
        status: "published",
        visibility: "public",
        post_type: "post",
        is_password_protected: false,
        encryption_hint: None,
    })
    .into_response()
}

pub(super) async fn fetch(
    State(s): State<App>,
    path: IdPath,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    let lang = public::query_language(&query, &headers);
    let Ok(Path(raw)) = path else {
        return error(Failure::Invalid, lang);
    };
    // Axum prefers the literal /id/ segment. Preserve the two existing
    // subresources of an article whose actual slug is "id".
    match raw.as_str() {
        "adjacent" => return public::adjacent_response(&s, "id", true, lang).await,
        "similar" => return similar::respond(&s, "id", true, &query, lang).await,
        _ => {}
    }
    let Some(id) = legacy_read::integer(&raw) else {
        return error(Failure::Invalid, lang);
    };
    if id <= 0 {
        return error(Failure::Missing, lang);
    }
    match s.db.article_by_id(id).await {
        Ok(Some(article)) if articles::valid_slug(&article.post.slug) => detail(id, article, lang),
        Ok(_) => error(Failure::Missing, lang),
        Err(e) => error(Failure::from(e), lang),
    }
}

pub(super) async fn page(
    State(s): State<App>,
    Extension(lang): Extension<Lang>,
    path: IdPath,
) -> Response {
    let id = path.ok().and_then(|Path(raw)| legacy_read::integer(&raw));
    let Some(id) = id.filter(|id| *id > 0) else {
        return public::not_found(&s, lang);
    };
    // Only the slug is canonical. A permanent redirect would outlive row reuse.
    match s.db.article_slug_by_id(id).await {
        Ok(Some(slug)) if articles::valid_slug(&slug) => {
            Redirect::temporary(&lang.path(&rosetta_web::article_path(&slug))).into_response()
        }
        Ok(_) => public::not_found(&s, lang),
        Err(e) => {
            let failure = Failure::from(e);
            (
                Status::INTERNAL_SERVER_ERROR,
                Html(s.page(lang).read_error(500, failure.message(lang))),
            )
                .into_response()
        }
    }
}
