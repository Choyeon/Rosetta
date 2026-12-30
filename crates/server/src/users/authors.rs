//! Per-request author views. These responses never enter the shared document cache.
use super::*;
use axum::http::Uri;
use rosetta_database::{Author, AuthorKey, Post};

const DIRECTORY_SIZE: i64 = 12;
const POSTS_SIZE: i64 = 10;

pub(super) fn api() -> Router<App> {
    let mut router = Router::new();
    for root in ["/api/v1/users", "/api/users"] {
        router = router
            .route(&format!("{root}/authors"), get(directory))
            .route(&format!("{root}/{{id}}/comments"), get(contributions))
            .route(
                &format!("{root}/username/{{username}}/preferences"),
                get(privacy),
            );
        for path in ["{id}", "username/{username}"] {
            let base = format!("{root}/{path}");
            router = router
                .route(&base, get(profile))
                .route(&format!("{base}/stats"), get(stats))
                .route(&format!("{base}/posts"), get(posts));
        }
    }
    router
}

pub(super) fn routes(l: Lang) -> Router<App> {
    Router::new()
        .route(&l.path("/authors"), get(index))
        .route(&l.path("/authors/{username}"), get(page))
        .route(&l.path("/authors/id/{id}"), get(page))
        .route(&l.path("/authors/id/{id}/comments"), get(comment_page))
}

#[derive(Deserialize)]
struct Lookup {
    username: Option<String>,
    id: Option<i64>,
}

impl Lookup {
    async fn find(&self, s: &Service, headers: &HeaderMap, public: bool) -> Result<Author> {
        let key = match (self.username.as_deref(), self.id) {
            (Some(name), None) if accounts::valid_text(name, 64) => AuthorKey::Username(name),
            (None, Some(id)) if id > 0 => AuthorKey::Id(id),
            _ => return Err(Failure::Missing),
        };
        let viewer = if public {
            None
        } else {
            match s.current(headers).await {
                Ok(user) => Some(user),
                Err(Failure::Unauthorized) => None,
                Err(e) => return Err(e),
            }
        };
        s.db.author(key, viewer.as_ref())
            .await?
            .ok_or(Failure::Missing)
    }
}

fn response(uri: &Uri, data: impl Serialize) -> Response {
    if uri.path().starts_with("/api/v1/") {
        ok(data).into_response()
    } else {
        Json(data).into_response()
    }
}

async fn profile(
    State(s): State<App>,
    headers: HeaderMap,
    Path(key): Path<Lookup>,
    uri: Uri,
) -> Result<Response> {
    Ok(response(&uri, key.find(&s, &headers, false).await?))
}

async fn privacy(
    State(s): State<App>,
    headers: HeaderMap,
    Path(key): Path<Lookup>,
    uri: Uri,
) -> Result<Response> {
    Ok(response(&uri, key.find(&s, &headers, false).await?.privacy))
}

async fn stats(
    State(s): State<App>,
    headers: HeaderMap,
    Path(key): Path<Lookup>,
    uri: Uri,
) -> Result<Response> {
    let author = key.find(&s, &headers, false).await?;
    let (comments, likes) = s.db.author_engagement(&author).await?;
    let (count, views) = if author.stats_visible() {
        s.db.author_post_totals(author.id).await?
    } else {
        (0, 0)
    };
    Ok(response(
        &uri,
        json!({
            "user_id":author.id,"posts_count":count,"joined_at":author.created_at,
            "comments_count":comments,"total_views":views,"total_likes":likes
        }),
    ))
}

#[derive(Deserialize)]
struct Window {
    page: Option<u32>,
    page_size: Option<i64>,
}

impl Window {
    fn bounds(&self, default: i64, max: i64) -> Result<(i64, i64)> {
        let page = self.page.unwrap_or(1);
        let size = self.page_size.unwrap_or(default);
        if page == 0 || !(1..=max).contains(&size) {
            return Err(Failure::Invalid);
        }
        Ok((size, (i64::from(page) - 1) * size))
    }

    fn json(&self, uri: &Uri, items: impl Serialize, total: i64, size: i64) -> Result<Response> {
        let page = self.page.unwrap_or(1);
        let pages = total.unsigned_abs().div_ceil(size as u64);
        let mut data =
            json!({"items":items,"page":page,"page_size":size,"total":total,"total_pages":pages});
        if uri.path().starts_with("/api/v1/") {
            data["more"] = json!(u64::from(page) < pages);
        }
        Ok(response(uri, data))
    }
}

async fn directory(State(s): State<App>, Query(q): Query<Window>, uri: Uri) -> Result<Response> {
    let (size, offset) = q.bounds(DIRECTORY_SIZE, 100)?;
    let (items, total) = s.db.authors(size, offset).await?;
    q.json(&uri, items, total, size)
}

async fn publications(
    s: &Service,
    author: &Author,
    category: Option<&str>,
    tag: Option<&str>,
    size: i64,
    offset: i64,
) -> Result<(Vec<Post>, i64)> {
    if !author.posts_visible() {
        return Ok((vec![], 0));
    }
    let id = Some(author.id);
    let total = s.db.filtered_post_count(id, category, tag).await?;
    let items = if offset >= total {
        vec![]
    } else {
        s.db.filtered_posts_for(id, category, tag, size, offset)
            .await?
    };
    Ok((items, total))
}

impl Service {
    /// The old author page fetches these rows alongside profile and stats.
    /// Only the profile reports a missing author. Collection queries stay empty.
    pub(crate) async fn author_archive(
        &self,
        headers: &HeaderMap,
        uri: &Uri,
        query: articles::PostQuery,
        username: String,
        page_size: Option<i64>,
    ) -> Result<Response> {
        let q = Window {
            page: Some(query.page),
            page_size,
        };
        let legacy = uri.path() == "/api/blog/posts";
        let (size, offset) = q.bounds(if legacy { 12 } else { articles::PAGE_SIZE }, 200)?;
        if !accounts::valid_text(&username, 150) {
            return Err(Failure::Invalid);
        }
        let key = Lookup {
            username: Some(username),
            id: None,
        };
        let (items, total) = match key.find(self, headers, false).await {
            Ok(a) => {
                publications(
                    self,
                    &a,
                    query.category.as_deref(),
                    query.tag.as_deref(),
                    size,
                    offset,
                )
                .await?
            }
            Err(Failure::Missing) => (Vec::new(), 0),
            Err(e) => return Err(e),
        };
        if legacy {
            // Use the stable public slug for the legacy component's list key.
            let rows = items
                .iter()
                .map(|p| {
                    json!({
                        "id": p.slug, "slug": p.slug, "title": p.title, "excerpt": p.body,
                        "category": p.category, "tags": p.tags, "published_at": p.published_at,
                        "is_pinned": p.is_pinned, "word_count": p.word_count,
                    })
                })
                .collect::<Vec<_>>();
            return q.json(uri, rows, total, size);
        }
        q.json(uri, items, total, size)
    }
}

async fn contributions(
    State(s): State<App>,
    headers: HeaderMap,
    Path(key): Path<Lookup>,
    Query(q): Query<Window>,
    uri: Uri,
) -> Result<Response> {
    let (size, _) = q.bounds(10, 50)?;
    let author = key.find(&s, &headers, false).await?;
    let list =
        s.db.author_comments(&author, q.page.unwrap_or(1).into(), size)
            .await?;
    q.json(&uri, list.items, list.total, size)
}

async fn comment_page(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    headers: HeaderMap,
    Path(key): Path<Lookup>,
    Query(q): Query<Browse>,
) -> Result<Response> {
    let page = q.page.unwrap_or(1);
    if page == 0 {
        return Ok(public::not_found(&s, l));
    }
    let author = match key.find(&s, &headers, q.public).await {
        Ok(a) => a,
        Err(Failure::Missing) => return Ok(public::not_found(&s, l)),
        Err(e) => return Err(e),
    };
    let list = s.db.author_comments(&author, i64::from(page), 10).await?;
    if page > 1 && list.items.is_empty() {
        return Ok(public::not_found(&s, l));
    }
    Ok(Html(s.page(l).author_comments(&author, &list, q.public)).into_response())
}

async fn posts(
    State(s): State<App>,
    headers: HeaderMap,
    Path(key): Path<Lookup>,
    Query(q): Query<Window>,
    uri: Uri,
) -> Result<Response> {
    let author = key.find(&s, &headers, false).await?;
    let (size, offset) = q.bounds(POSTS_SIZE, 50)?;
    let (items, total) = publications(&s, &author, None, None, size, offset).await?;
    if uri.path().starts_with("/api/users/") {
        let legacy=items.iter().map(|post|json!({
            "slug":post.slug,"title":post.title,"excerpt":post.body,"published_at":post.published_at,
            "category":post.category,"tags":post.tags
        })).collect::<Vec<_>>();
        return q.json(&uri, legacy, total, size);
    }
    q.json(&uri, items, total, size)
}

#[derive(Deserialize)]
struct Browse {
    page: Option<u32>,
    #[serde(default)]
    public: bool,
}

async fn index(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Query(q): Query<Browse>,
) -> Result<Response> {
    let n = q.page.unwrap_or(1);
    if n == 0 {
        return Ok(public::not_found(&s, l));
    }
    let (items, total) =
        s.db.authors(DIRECTORY_SIZE, (i64::from(n) - 1) * DIRECTORY_SIZE)
            .await?;
    if n > 1 && items.is_empty() {
        return Ok(public::not_found(&s, l));
    }
    Ok(Html(
        s.page(l)
            .authors(&items, n, i64::from(n) * DIRECTORY_SIZE < total),
    )
    .into_response())
}

async fn page(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    headers: HeaderMap,
    Path(key): Path<Lookup>,
    Query(q): Query<Browse>,
) -> Result<Response> {
    let n = q.page.unwrap_or(1);
    if n == 0 {
        return Ok(public::not_found(&s, l));
    }
    let author = match key.find(&s, &headers, q.public).await {
        Ok(a) => a,
        Err(Failure::Missing) => return Ok(public::not_found(&s, l)),
        Err(e) => return Err(e),
    };
    let (items, total) = publications(
        &s,
        &author,
        None,
        None,
        POSTS_SIZE,
        (i64::from(n) - 1) * POSTS_SIZE,
    )
    .await?;
    if n > 1 && items.is_empty() {
        return Ok(public::not_found(&s, l));
    }
    Ok(Html(s.page(l).author(
        &author,
        &items,
        total,
        n,
        i64::from(n) * POSTS_SIZE < total,
        q.public,
    ))
    .into_response())
}
