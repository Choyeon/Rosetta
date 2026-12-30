//! The blog API returns an unpaged public array, even to moderators.
use super::*;

// This contract always includes is_pinned, including false. Keep the paged
// endpoints' sparse flag and private HTML form fields out of this serializer.
#[derive(Serialize)]
struct BlogComment<'a> {
    id: i64,
    post_id: i64,
    parent_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    author_website: Option<&'a str>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    is_guest: bool,
    author_name: &'a str,
    content: &'a str,
    status: &'a str,
    created_at: &'a str,
    is_pinned: bool,
    likes_count: i64,
    reply_total: i64,
    replies: Vec<BlogComment<'a>>,
}

impl<'a> From<&'a Comment> for BlogComment<'a> {
    fn from(row: &'a Comment) -> Self {
        Self {
            id: row.id,
            post_id: row.post_id,
            parent_id: row.parent_id,
            author_name: &row.author_name,
            author_website: row.author_website.as_deref(),
            is_guest: row.is_guest,
            content: &row.content,
            status: &row.status,
            created_at: &row.created_at,
            is_pinned: row.is_pinned,
            likes_count: row.likes_count,
            reply_total: row.reply_total,
            replies: row.replies.iter().map(Self::from).collect(),
        }
    }
}

pub(crate) async fn fetch(
    State(s): State<App>,
    path: by_id::IdPath,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    let lang = public::query_language(&query, &headers);
    let Some(id) = path.ok().and_then(|Path(raw)| legacy_read::integer(&raw)) else {
        return by_id::error(Failure::Invalid, lang);
    };
    if id <= 0 {
        return Json(Vec::<BlogComment>::new()).into_response();
    }
    match s.db.public_comment_tree(ReadingTarget::Id(id)).await {
        Ok(rows) => Json(
            rows.unwrap_or_default()
                .iter()
                .map(BlogComment::from)
                .collect::<Vec<_>>(),
        )
        .into_response(),
        Err(e) => by_id::error(e.into(), lang),
    }
}

pub(crate) async fn page(
    State(s): State<App>,
    Extension(lang): Extension<Lang>,
    Path(slug): Path<String>,
) -> Response {
    if !articles::valid_slug(&slug) {
        return public::not_found(&s, lang);
    }
    match s
        .db
        .public_comment_tree(ReadingTarget::Slug(&slug, None))
        .await
    {
        Ok(Some(roots)) => Html(s.page(lang).comment_tree(&slug, &roots)).into_response(),
        Ok(None) => public::not_found(&s, lang),
        Err(e) => history::page_error(&s, lang, e.into()),
    }
}
