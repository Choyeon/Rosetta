//! Cache only successful, public representations. The key contains all inputs
//! that change the visible document, independent of query parameter order.

use super::*;
use articles::{Pagination, PostQuery};

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub(super) enum HotRead {
    Home(Lang, Option<u64>, rosetta_database::HomeSelection),
    List(u32),
}

impl Service {
    /// Share in-flight renders only when both the database snapshot and the
    /// service generation agree. A failed clock probe falls back to a live read.
    pub(super) async fn hot_read(
        &self,
        revision: rosetta_database::PublicRevision,
        key: HotRead,
        render: impl Future<Output = Result<Bytes>>,
    ) -> Result<Bytes> {
        let generation = self.generation.load(Ordering::Acquire);
        self.hot_reads
            .try_get_with((generation, revision, key), render)
            .await
            .map_err(|e| *e)
    }
}
use rosetta_database::{ArticleHead, Post, PostAuthor, PostLink};
use rosetta_web::{LANGUAGES, PostFilters};

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub(super) enum CacheKey {
    Page(Document, Option<rosetta_database::PublicRevision>),
    Sitemap(Sitemap),
    Article(Lang, String, ArticleView, Arc<ArticleHead>, Arc<[PostLink]>),
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(super) enum ArticleView {
    Html,
    Api,
    Legacy,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub(super) enum Document {
    Posts(Lang, PostQuery),
    Terms(Lang, Kind),
    TermPosts(Lang, Kind, String, u32),
    Calendar(Lang, Option<calendar::Period>, u32),
    Rss(Lang, Option<String>, Option<String>),
}

impl Document {
    async fn render(&self, s: &Service) -> Result<Bytes> {
        let site = s.site.get().ok_or(Failure::SetupRequired)?;
        let html = match self {
            Self::Posts(l, q) => {
                let categories = s.db.terms(Kind::Category).await?;
                let tags = s.db.terms(Kind::Tag).await?;
                let category = q.category.as_deref();
                let tag = q.tag.as_deref();
                if category.is_some_and(|c| !categories.iter().any(|row| row.term.slug == c))
                    || tag.is_some_and(|t| !tags.iter().any(|row| row.term.slug == t))
                {
                    return Err(Failure::Missing);
                }
                let posts = s.window(q.page, category, tag).await?;
                s.page(*l).post_listing(
                    false,
                    &posts.items,
                    q.page,
                    posts.more,
                    PostFilters {
                        categories: &categories,
                        tags: &tags,
                        category,
                        tag,
                    },
                )
            }
            Self::Terms(l, kind) => s.page(*l).directory(*kind, &s.db.terms(*kind).await?),
            Self::TermPosts(l, kind, slug, n) => {
                let row = s.db.term(*kind, slug).await?.ok_or(Failure::Missing)?;
                let (category, tag) = match kind {
                    Kind::Category => (Some(slug.as_str()), None),
                    Kind::Tag => (None, Some(slug.as_str())),
                };
                let posts = s.window(*n, category, tag).await?;
                s.page(*l)
                    .archive(*kind, &row, &posts.items, *n, posts.more)
            }
            Self::Calendar(l, period, page) => s.archive_html(*l, *period, *page).await?,
            Self::Rss(l, category, tag) => {
                let (category, tag) = (category.as_deref(), tag.as_deref());
                let posts =
                    s.db.filtered_posts(category, tag, articles::PAGE_SIZE, 0)
                        .await?;
                // Arbitrary unknown slugs must not fill the cache with empty feeds.
                if posts.is_empty() && (category.is_some() || tag.is_some()) {
                    return Err(Failure::Missing);
                }
                feeds::rss(&s.base, site, &posts, *l, category, tag)
            }
        };
        Ok(html.into())
    }

    pub(super) async fn respond(self, s: &Service) -> Result<Response> {
        let (mime, lang) = match &self {
            Self::Rss(l, ..) => ("application/rss+xml; charset=utf-8", *l),
            Self::Posts(l, _)
            | Self::Terms(l, _)
            | Self::TermPosts(l, ..)
            | Self::Calendar(l, ..) => ("text/html; charset=utf-8", *l),
        };
        let revision = s.public_clock.snapshot().await.map(|snap| snap.revision);
        let result = if revision.is_none() && s.public_clock.enabled() {
            self.render(s).await.map_err(Arc::new)
        } else {
            let key = (
                s.generation.load(Ordering::Acquire),
                CacheKey::Page(self.clone(), revision),
            );
            s.pages.try_get_with(key, self.render(s)).await
        };
        match result {
            Ok(bytes) => Ok((
                [
                    (header::CONTENT_TYPE, mime),
                    (header::CACHE_CONTROL, "public, max-age=0, must-revalidate"),
                ],
                bytes,
            )
                .into_response()),
            Err(e) if matches!(*e, Failure::Missing) => {
                if let Self::Rss(_, category, tag) = self {
                    let xml = feeds::rss(
                        &s.base,
                        s.site.get().ok_or(Failure::SetupRequired)?,
                        &[],
                        lang,
                        category.as_deref(),
                        tag.as_deref(),
                    );
                    return Ok(([(header::CONTENT_TYPE, mime)], xml).into_response());
                }
                Ok(not_found(s, lang))
            }
            Err(e) => Err(*e),
        }
    }
}

pub(super) async fn index(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Query(q): Query<PostQuery>,
) -> Result<Response> {
    let Ok(query) = q.normalize() else {
        return Ok(not_found(&s, l));
    };
    Document::Posts(l, query).respond(&s).await
}

pub(super) async fn directory(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Extension(kind): Extension<Kind>,
) -> Result<Response> {
    Document::Terms(l, kind).respond(&s).await
}

pub(super) async fn archive(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Extension(kind): Extension<Kind>,
    Path(slug): Path<String>,
    Query(q): Query<Pagination>,
) -> Result<Response> {
    Document::TermPosts(l, kind, slug, q.page).respond(&s).await
}

#[derive(Serialize)]
struct Detail<'a> {
    allow_comments: bool,
    likes_count: i64,
    #[serde(flatten)]
    post: &'a Post,
    author: Option<&'a PostAuthor>,
    series: Option<Brief<'a>>,
}

#[derive(Serialize)]
struct Brief<'a> {
    id: i64,
    slug: &'a str,
    title: &'a str,
    post_count: i64,
    position: i64,
    prev: Option<&'a PostLink>,
    next: Option<&'a PostLink>,
}

impl ArticleView {
    async fn render(
        self,
        s: &Service,
        lang: Lang,
        slug: &str,
        head: &ArticleHead,
        related: &[PostLink],
        reader: Option<(&str, rosetta_database::ReaderState)>,
    ) -> Result<Bytes> {
        let post = s.db.post(slug).await?.ok_or(Failure::Missing)?;
        // Never attach a previous occupant's byline to a recycled URL.
        if post.generation != head.generation || post.published_at != head.published_at {
            return Err(Failure::Stale);
        }
        let author = head.author.as_ref();
        let series = head.series.as_deref().map(|book| Brief {
            id: book.id,
            slug: &book.slug,
            title: lang.chapter_series_title(book),
            post_count: book.post_count,
            position: book.position,
            prev: book.prev.as_ref(),
            next: book.next.as_ref(),
        });
        let encoded = match self {
            Self::Html => {
                let policy = s.current_comment_policy().await?;
                return Ok(s
                    .page(lang)
                    .article(
                        &post,
                        author,
                        head.series.as_deref(),
                        &head.adjacent,
                        related,
                        rosetta_web::ArticleActions {
                            count: head.likes_count,
                            comments_open: policy.enabled && head.allow_comments,
                            guest_comments: policy.guests,
                            comment_max: policy.max_length,
                            reader,
                        },
                    )
                    .into());
            }
            Self::Api => serde_json::to_vec(&Success {
                success: true,
                data: Detail {
                    allow_comments: head.allow_comments,
                    likes_count: head.likes_count,
                    post: &post,
                    author,
                    series,
                },
            }),
            Self::Legacy => serde_json::to_vec(&json!({
                "allow_comments":head.allow_comments,"likes_count":head.likes_count,"id": post.slug, "slug": post.slug, "title": post.title, "content": post.body,
                "category": post.category, "tags": post.tags, "published_at": post.published_at, "series":series,
                "is_pinned": post.is_pinned, "word_count": post.word_count, "author": author,
            })),
        };
        encoded.map(Bytes::from).map_err(|_| Failure::Internal)
    }

    async fn bytes(
        self,
        s: &Service,
        lang: Lang,
        slug: String,
        headers: &HeaderMap,
        method: Method,
    ) -> Result<Bytes> {
        if !articles::valid_slug(&slug) {
            return Err(Failure::Missing);
        }
        // Check publication and visitor visibility even on a hot hit. Comparing the
        // actual public fields also catches changes made through a different router.
        let (head, reader) = if self == Self::Html {
            match s.current(headers).await {
                Ok(user) => {
                    let (head, flags) =
                        s.db.article_for_reader(&slug, &user)
                            .await?
                            .ok_or(Failure::Missing)?;
                    (head, Some((user.id, flags)))
                }
                Err(Failure::Unauthorized) => (
                    s.db.article_page_head(&slug)
                        .await?
                        .ok_or(Failure::Missing)?,
                    None,
                ),
                Err(e) => return Err(e),
            }
        } else {
            (
                s.db.article_head(&slug).await?.ok_or(Failure::Missing)?,
                None,
            )
        };
        let article_generation = head.generation;
        let bytes = self
            .representation(s, lang, &slug, headers, head, reader)
            .await?;
        // Count successful HTML GETs, including cache hits. A failed metric
        // must not turn a rendered article into a failed request.
        if self == Self::Html
            && method == Method::GET
            && s.public_clock
                .record_view(&slug, article_generation)
                .await
                .is_err()
        {
            tracing::warn!("could not record article view");
        }
        Ok(bytes)
    }

    async fn representation(
        self,
        s: &Service,
        lang: Lang,
        slug: &str,
        headers: &HeaderMap,
        head: ArticleHead,
        reader: Option<(i64, rosetta_database::ReaderState)>,
    ) -> Result<Bytes> {
        let generation = s.generation.load(Ordering::Acquire);
        // Only a private, uncached HTML response can start a history report.
        let edition =
            reader.map(|(id, flags)| (history::edition(id, slug, head.generation), flags));
        let personal = edition
            .as_ref()
            .map(|(stamp, flags)| (stamp.as_str(), *flags));
        let related: Arc<[PostLink]> = if self == Self::Html {
            let snapshot = if personal.is_none()
                && !headers.contains_key(header::COOKIE)
                && !headers.contains_key(header::AUTHORIZATION)
            {
                s.public_clock.snapshot().await
            } else {
                None
            };
            match s.recommendations.links(&s.db, slug, &head, snapshot).await {
                Ok(links) => links.into(),
                // A ranking failure must not hide the article or replay an
                // old list. Do not cache the degraded document.
                Err(Failure::Internal) => {
                    return self.render(s, lang, slug, &head, &[], personal).await;
                }
                Err(e) => return Err(e),
            }
        } else {
            Arc::default()
        };
        if personal.is_some()
            || headers.contains_key(header::COOKIE)
            || headers.contains_key(header::AUTHORIZATION)
            || slug.bytes().all(|b| b.is_ascii_digit())
        {
            return self.render(s, lang, slug, &head, &related, personal).await;
        }
        let head = Arc::new(head);
        let key = CacheKey::Article(
            lang,
            slug.to_owned(),
            self,
            Arc::clone(&head),
            related.clone(),
        );
        s.pages
            .try_get_with(
                (generation, key),
                self.render(s, lang, slug, &head, &related, None),
            )
            .await
            .map_err(|e| *e)
    }

    pub(super) async fn respond(
        self,
        s: &Service,
        lang: Lang,
        slug: String,
        headers: &HeaderMap,
        method: Method,
    ) -> Response {
        // The HTTP guard defaults to no-store. Only this process can recheck
        // the author's current visibility before reusing a representation.
        match self.bytes(s, lang, slug, headers, method).await {
            Ok(bytes) if self == Self::Html => Html(bytes).into_response(),
            Ok(bytes) => ([(header::CONTENT_TYPE, "application/json")], bytes).into_response(),
            Err(Failure::Missing) if self == Self::Html => not_found(s, lang),
            Err(e) if self == Self::Html => (
                e.details().0,
                Html(
                    s.page(lang)
                        .read_error(e.details().0.as_u16(), e.message(lang)),
                ),
            )
                .into_response(),
            Err(e) => e.response_in(lang),
        }
    }
}

pub(super) async fn detail(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Path(slug): Path<String>,
    headers: HeaderMap,
    method: Method,
) -> Response {
    ArticleView::Html
        .respond(&s, l, slug, &headers, method)
        .await
}

#[derive(Deserialize)]
pub(super) struct DetailQuery {
    lang: Option<String>,
}

pub(super) fn detail_language(lang: Option<&str>, headers: &HeaderMap) -> Lang {
    Lang::ALL
        .into_iter()
        .find(|l| Some(LANGUAGES[*l as usize].0) == lang)
        .unwrap_or_else(|| users::language(headers))
}

pub(super) fn query_language(query: &[(String, String)], headers: &HeaderMap) -> Lang {
    let mut languages = query
        .iter()
        .filter(|(k, _)| k == "lang")
        .map(|(_, v)| v.as_str());
    detail_language(
        languages.next().filter(|_| languages.next().is_none()),
        headers,
    )
}

pub(super) async fn adjacent(
    State(s): State<App>,
    uri: axum::http::Uri,
    Path(slug): Path<String>,
    Query(q): Query<DetailQuery>,
    headers: HeaderMap,
) -> Response {
    let lang = detail_language(q.lang.as_deref(), &headers);
    adjacent_response(&s, &slug, uri.path().starts_with("/api/blog/"), lang).await
}

pub(super) async fn adjacent_response(
    s: &Service,
    slug: &str,
    legacy: bool,
    lang: Lang,
) -> Response {
    if !articles::valid_slug(slug) {
        return Failure::Missing.response_in(lang);
    }
    // Both contracts use the success envelope. The projection is already the
    // entire response, so there is no body rendering to cache here.
    match s.db.adjacent_posts(slug, legacy).await {
        Ok(Some(pair)) => ok(pair).into_response(),
        Ok(None) => Failure::Missing.response_in(lang),
        Err(e) => Failure::from(e).response_in(lang),
    }
}

pub(super) async fn fetch(
    State(s): State<App>,
    uri: axum::http::Uri,
    Path(slug): Path<String>,
    Query(q): Query<DetailQuery>,
    headers: HeaderMap,
) -> Response {
    let lang = detail_language(q.lang.as_deref(), &headers);
    let view = if uri.path().starts_with("/api/v1/") {
        ArticleView::Api
    } else {
        ArticleView::Legacy
    };
    view.respond(&s, lang, slug, &headers, Method::GET).await
}

#[derive(Deserialize)]
pub(super) struct FeedQuery {
    lang: Option<String>,
    category: Option<String>,
    tag: Option<String>,
}

fn disabled_feed(code: &str, message: &str) -> Response {
    (
        Status::NOT_FOUND,
        [(header::CACHE_CONTROL, "no-store, private")],
        Json(json!({"success":false, "error_code":code, "message":message})),
    )
        .into_response()
}

pub(super) async fn rss(State(s): State<App>, Query(q): Query<FeedQuery>) -> Result<Response> {
    if !s.seo_config.read(&s.db).await?.site.rss_enabled() {
        return Ok(disabled_feed("RSS_DISABLED", "订阅源已关闭"));
    }
    let code = q.lang.as_deref().unwrap_or("zh");
    let lang = Lang::ALL
        .into_iter()
        .find(|l| LANGUAGES[*l as usize].0 == code)
        .ok_or(Failure::Invalid)?;
    let category = articles::filter_slug(q.category)?;
    let tag = articles::filter_slug(q.tag)?;
    Document::Rss(lang, category, tag).respond(&s).await
}

async fn add_taxonomies(s: &Service, map: &mut feeds::Sitemap<'_>) -> Result<()> {
    map.taxonomies(
        &s.db.terms(Kind::Category).await?,
        &s.db.terms(Kind::Tag).await?,
        &s.db.series_list(true).await?,
        &s.db.sitemap_authors().await?,
    );
    Ok(())
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(super) enum Sitemap {
    Site,
    Seo,
    Pages,
    Posts(u32),
    Taxonomies,
}

impl Sitemap {
    const CACHED: [Self; 2] = [Self::Site, Self::Seo];

    async fn render(self, s: &Service) -> Result<Bytes> {
        let mut map = feeds::Sitemap::new(&s.base);
        match self {
            Self::Site => {
                map.pages(&s.db.archive_counts(None, None).await?);
                add_taxonomies(s, &mut map).await?;
                for post in s.db.sitemap_posts().await? {
                    map.post(&post.slug);
                }
            }
            Self::Seo => {
                for (slug, modified) in s.db.seo_sitemap_posts().await? {
                    map.seo_post(&slug, &modified);
                }
                for kind in Kind::ALL {
                    map.seo_terms(kind, &s.db.terms(kind).await?);
                }
            }
            Self::Pages => map.pages(&s.db.archive_counts(None, None).await?),
            Self::Posts(page) => {
                for slug in s.db.sitemap_post_slugs(page).await? {
                    map.post(&slug);
                }
            }
            Self::Taxonomies => add_taxonomies(s, &mut map).await?,
        }
        Ok(map.finish().into())
    }

    async fn respond(self, s: &Service) -> Result<Response> {
        let cached = Self::CACHED.contains(&self);
        // An in-flight fill can complete after invalidation. Don't serve its
        // bytes even to the original caller. Bound retries during write bursts.
        for _ in 0..3 {
            let epoch = s.sitemap_generation.load(Ordering::Acquire);
            if !s.seo_config.read(&s.db).await?.site.sitemap_enabled() {
                return Ok(disabled_feed("SITEMAP_DISABLED", "站点地图已关闭"));
            }
            let bytes = if cached {
                let key = (epoch, CacheKey::Sitemap(self));
                s.pages
                    .try_get_with(key, self.render(s))
                    .await
                    .map_err(|e| *e)?
            } else {
                self.render(s).await?
            };
            if epoch == s.sitemap_generation.load(Ordering::Acquire) {
                let policy = if cached {
                    "public, max-age=0, must-revalidate"
                } else {
                    "no-store, private"
                };
                return Ok((
                    [
                        (header::CONTENT_TYPE, "application/xml; charset=utf-8"),
                        (header::CACHE_CONTROL, policy),
                    ],
                    bytes,
                )
                    .into_response());
            }
        }
        Ok((Status::SERVICE_UNAVAILABLE, [(header::RETRY_AFTER, "1")]).into_response())
    }
}

impl Service {
    pub(super) async fn refresh_sitemaps(&self, actor: Staff, headers: &HeaderMap) -> Result<()> {
        let old = {
            let _guard = self.active_staff_lock(actor, headers).await?;
            self.sitemap_generation.fetch_add(1, Ordering::AcqRel)
        };
        // New readers already use fresh keys, independently of async eviction.
        for map in Sitemap::CACHED {
            self.pages.invalidate(&(old, CacheKey::Sitemap(map))).await;
        }
        Ok(())
    }
}

pub(super) async fn sitemap_pages(State(s): State<App>) -> Result<Response> {
    Sitemap::Pages.respond(&s).await
}

#[derive(Deserialize)]
pub(super) struct SitemapPage {
    page: Option<String>,
}

pub(super) async fn sitemap_posts(
    State(s): State<App>,
    Query(query): Query<SitemapPage>,
) -> Result<Response> {
    let page = query
        .page
        .as_deref()
        .unwrap_or("1")
        .parse::<u32>()
        .ok()
        .filter(|p| *p > 0)
        .ok_or(Failure::Invalid)?;
    Sitemap::Posts(page).respond(&s).await
}

pub(super) async fn sitemap_taxonomies(State(s): State<App>) -> Result<Response> {
    Sitemap::Taxonomies.respond(&s).await
}

pub(super) async fn sitemap(State(s): State<App>) -> Result<Response> {
    Sitemap::Site.respond(&s).await
}

pub(super) async fn seo_sitemap(State(s): State<App>) -> Result<Response> {
    Sitemap::Seo.respond(&s).await
}

pub(super) fn not_found(s: &Service, l: Lang) -> Response {
    (Status::NOT_FOUND, Html(s.page(l).missing())).into_response()
}

pub(super) async fn missing(State(s): State<App>, uri: axum::http::Uri) -> Response {
    if uri.path().starts_with("/api/") {
        return Failure::Missing.into_response();
    }
    not_found(&s, localized_path(uri.path()).0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn comment_like_keeps_anonymous_listing_and_article_cached() -> anyhow::Result<()> {
        use rosetta_database::{ReadingTarget, Review};
        let db = Database::connect("sqlite::memory:").await?;
        db.install("Notes", "owner", "fixture").await?;
        db.publish("note", "Title", "Body").await?;
        let owner = db.user(1).await?.unwrap();
        db.create_comment(&owner, ReadingTarget::Id(1), "First", Review::Automatic)
            .await?;
        let s = Arc::new(Service::new(
            db,
            String::new(),
            OnceLock::from("Notes".to_owned()),
            tokio::sync::broadcast::channel(1).0,
        ));
        let listing = Document::Posts(
            Lang::En,
            PostQuery {
                page: 1,
                category: None,
                tag: None,
            },
        );
        let key = (0, CacheKey::Page(listing.clone(), None));
        listing.respond(&s).await.unwrap();
        let before = s.pages.get(&key).await.unwrap();
        let guest = HeaderMap::new();
        let article = || ArticleView::Html.bytes(&s, Lang::En, "note".into(), &guest, Method::GET);
        let html = article().await.unwrap();
        let response = comments::likes::like(
            State(s.clone()),
            None,
            "/api/comments/1/like".parse()?,
            Path("1".into()),
            Query(vec![]),
            HeaderMap::new(),
        )
        .await;
        assert_eq!(response.status(), Status::OK);
        assert_eq!(s.generation.load(Ordering::Acquire), 0);
        assert_eq!(s.pages.get(&key).await.unwrap().as_ptr(), before.as_ptr());
        assert_eq!(article().await.unwrap().as_ptr(), html.as_ptr());
        Ok(())
    }

    #[tokio::test]
    async fn similar_html_cache_tracks_visible_order_but_not_raw_view_totals() -> anyhow::Result<()>
    {
        let db = Database::connect("sqlite::memory:").await?;
        db.install("Notes", "owner", "fixture").await?;
        for slug in ["anchor", "left", "right"] {
            assert!(db.publish(slug, "Equal", "Text").await?);
        }
        let s = Service::new(
            db,
            String::new(),
            OnceLock::from("Notes".to_owned()),
            tokio::sync::broadcast::channel(1).0,
        );
        let guest = HeaderMap::new();
        let read = |view: ArticleView, slug: &str| {
            view.bytes(&s, Lang::En, slug.to_owned(), &guest, Method::GET)
        };
        let html = read(ArticleView::Html, "anchor").await.unwrap();
        let api = read(ArticleView::Api, "anchor").await.unwrap();
        assert_eq!(
            html.as_ptr(),
            read(ArticleView::Html, "anchor").await.unwrap().as_ptr()
        );
        read(ArticleView::Html, "left").await.unwrap();
        let changed = read(ArticleView::Html, "anchor").await.unwrap();
        assert_ne!(html, changed);
        read(ArticleView::Html, "left").await.unwrap();
        assert_eq!(
            changed.as_ptr(),
            read(ArticleView::Html, "anchor").await.unwrap().as_ptr()
        );
        assert_eq!(
            api.as_ptr(),
            read(ArticleView::Api, "anchor").await.unwrap().as_ptr()
        );
        Ok(())
    }

    #[tokio::test]
    async fn adjacent_cache_tracks_only_rendered_links_on_the_html_view() -> anyhow::Result<()> {
        let db = Database::connect("sqlite::memory:").await?;
        db.install("Notes", "owner", "fixture").await?;
        assert!(db.publish("a", "Anchor", "Text").await?);
        assert!(db.publish("b", "Neighbor", "Text").await?);
        let s = Service::new(
            db,
            String::new(),
            OnceLock::from("Notes".to_string()),
            tokio::sync::broadcast::channel(1).0,
        );
        let guest = HeaderMap::new();
        let read = |view: ArticleView| view.bytes(&s, Lang::En, "a".into(), &guest, Method::GET);
        let html = read(ArticleView::Html).await.unwrap();
        let api = read(ArticleView::Api).await.unwrap();
        assert!(s.db.update("b", "Neighbor", "Changed body").await?);
        assert_eq!(
            html.as_ptr(),
            read(ArticleView::Html).await.unwrap().as_ptr()
        );
        assert!(s.db.update("b", "Revised", "Changed body").await?);
        let changed = read(ArticleView::Html).await.unwrap();
        assert_ne!(html, changed);
        assert_eq!(
            changed.as_ptr(),
            read(ArticleView::Html).await.unwrap().as_ptr()
        );
        assert_eq!(api.as_ptr(), read(ArticleView::Api).await.unwrap().as_ptr());
        assert!(s.db.withdraw("b", "base", None).await?);
        let alone = read(ArticleView::Html).await.unwrap();
        assert!(!std::str::from_utf8(&alone)?.contains("post-navigation"));
        Ok(())
    }

    #[tokio::test]
    async fn byline_cache_reuses_only_current_anonymous_representations() -> anyhow::Result<()> {
        let db = Database::connect("sqlite::memory:").await?;
        db.install("Notes", "owner", "fixture").await?;
        for slug in ["oak", "123"] {
            assert!(db.publish(slug, "Leaf", "Green").await?);
        }
        let s = Service::new(
            db,
            String::new(),
            OnceLock::from("Notes".to_string()),
            tokio::sync::broadcast::channel(1).0,
        );
        let guest = HeaderMap::new();
        let mut private = HeaderMap::new();
        private.insert(header::COOKIE, HeaderValue::from_static(""));
        for view in [ArticleView::Html, ArticleView::Api, ArticleView::Legacy] {
            let read = |slug: &str, headers| {
                view.bytes(&s, Lang::Zh, slug.to_owned(), headers, Method::GET)
            };
            let first = read("oak", &guest).await.unwrap();
            let hot = read("oak", &guest).await.unwrap();
            // Moka clones Bytes by reference. A fresh render cannot share
            // the allocation while the original response is still alive.
            assert_eq!(first.as_ptr(), hot.as_ptr());
            assert_ne!(
                first.as_ptr(),
                read("oak", &private).await.unwrap().as_ptr()
            );
            let numeric = read("123", &guest).await.unwrap();
            assert_ne!(
                numeric.as_ptr(),
                read("123", &guest).await.unwrap().as_ptr()
            );
            let mut p = s.db.user_profile(1).await?.unwrap();
            p.user.email = Some(format!("{view:?}@example.test"));
            p.bio = Some(format!("private {view:?}"));
            p.cover_image = Some(format!("/media/{view:?}"));
            let mut p = s.db.save_profile(&p).await?.unwrap();
            assert_eq!(hot.as_ptr(), read("oak", &guest).await.unwrap().as_ptr());
            p.user.nickname = Some(format!("Writer {view:?}"));
            s.db.save_profile(&p).await?.unwrap();
            let changed = read("oak", &guest).await.unwrap();
            assert_ne!(first, changed);
            assert_eq!(
                changed.as_ptr(),
                read("oak", &guest).await.unwrap().as_ptr()
            );
            s.changed();
            assert_ne!(
                changed.as_ptr(),
                read("oak", &guest).await.unwrap().as_ptr()
            );
        }
        Ok(())
    }
}
