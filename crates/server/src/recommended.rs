//! The recommendation API and the server-rendered homepage share one ranking.
use super::*;
use legacy_read::LocalizedTerm;
use rosetta_database::{
    RecommendationAudience, RecommendationList, RecommendationRequest, RecommendedPost,
};

pub(super) type HomeCache =
    Cache<(rosetta_database::PublicRevision, i64, Option<u64>), Arc<rosetta_database::HomeRanking>>;

pub(super) fn home_cache() -> HomeCache {
    Cache::builder()
        .max_capacity(4 * 1024 * 1024)
        .weigher(|_, ranking: &Arc<rosetta_database::HomeRanking>| ranking.weight())
        .time_to_live(Duration::from_secs(1))
        .build()
}

impl Service {
    async fn anonymous_home(
        &self,
        lang: Lang,
        snapshot: rosetta_database::PublicSnapshot,
    ) -> Result<Bytes> {
        let seed = self.exploration_seed().await;
        let key = (snapshot.revision, snapshot.second, seed);
        let ranking = self
            .home_rankings
            .try_get_with(key, async {
                self.db
                    .home_ranking(seed)
                    .await
                    .map(Arc::new)
                    .map_err(Failure::from)
            })
            .await
            .map_err(|e| *e)?;
        let selection = ranking.select(&snapshot);
        let key = public::HotRead::Home(lang, seed, selection.clone());
        self.hot_read(snapshot.revision, key, async {
            let (list, stats) = tokio::try_join!(
                async { self.db.home_cards(selection).await.map_err(Failure::from) },
                self.stats_for(Some(snapshot.revision))
            )?;
            // Selection and hydration use separate read snapshots. If a writer
            // or a scheduled publication raced this fill, use the live path.
            if self
                .public_clock
                .snapshot()
                .await
                .is_none_or(|s| s.revision != snapshot.revision)
            {
                return Err(Failure::Stale);
            }
            Ok(self.page(lang).home(&list, Some(stats)).into())
        })
        .await
    }

    async fn exploration_seed(&self) -> Option<u64> {
        self.exploration
            .get_with((), async { rand::random_bool(0.10).then(rand::random) })
            .await
    }

    async fn discover(
        &self,
        request: RecommendationRequest,
        headers: &HeaderMap,
    ) -> Result<RecommendationList> {
        let reader;
        let audience = match self.current(headers).await {
            Ok(user) => {
                reader = user;
                RecommendationAudience::Reader(&reader)
            }
            Err(Failure::Unauthorized) => {
                // Only anonymous requests may read or initialize this shared draw.
                let seed = self.exploration_seed().await;
                RecommendationAudience::Anonymous(seed)
            }
            Err(e) => return Err(e),
        };
        Ok(self.db.recommended_posts(request, audience).await?)
    }
}

pub(super) async fn home(
    State(s): State<App>,
    Extension(lang): Extension<Lang>,
    headers: HeaderMap,
) -> Response {
    if !headers.contains_key(header::COOKIE)
        && !headers.contains_key(header::AUTHORIZATION)
        && let Some(snapshot) = s.public_clock.snapshot().await
        && let Ok(bytes) = s.anonymous_home(lang, snapshot).await
    {
        return Html(bytes).into_response();
    }
    let (list, stats) = tokio::join!(
        s.discover(RecommendationRequest::Home, &headers),
        s.site_stats()
    );
    match list {
        Ok(list) => Html(s.page(lang).home(&list, stats.ok())).into_response(),
        Err(e) => (
            Status::INTERNAL_SERVER_ERROR,
            Html(s.page(lang).read_error(500, e.message(lang))),
        )
            .into_response(),
    }
}

// Only the legacy API has a path collision. /posts/recommended remains an article.
pub(super) async fn legacy_article(
    State(s): State<App>,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    let lang = public::query_language(&query, &headers);
    public::ArticleView::Legacy
        .respond(&s, lang, "recommended".into(), &headers, Method::GET)
        .await
}

#[derive(Serialize)]
pub(super) struct Card<'a> {
    id: i64,
    slug: &'a str,
    title: &'a str,
    excerpt: &'a str,
    published_at: &'a str,
    views: i64,
    likes_count: i64,
    comments_count: i64,
    is_pinned: bool,
    category: Option<LocalizedTerm<'a>>,
    tags: Vec<LocalizedTerm<'a>>,
    status: &'static str,
    visibility: &'static str,
    post_type: &'static str,
    is_password_protected: bool,
    encryption_hint: Option<&'static str>,
    has_audio: bool,
    has_video: bool,
    has_embed: bool,
}

pub(super) fn card(row: &RecommendedPost, lang: Lang) -> Card<'_> {
    let post = &row.post;
    let localize = |term| LocalizedTerm::new(term, lang);
    Card {
        id: row.id,
        slug: &post.slug,
        title: &post.title,
        excerpt: &post.body,
        published_at: &post.published_at,
        views: row.views,
        likes_count: row.likes_count,
        comments_count: row.comments_count,
        is_pinned: post.is_pinned,
        category: post.category.as_ref().map(localize),
        tags: post.tags.iter().map(localize).collect(),
        status: "published",
        visibility: "public",
        post_type: "post",
        is_password_protected: false,
        encryption_hint: None,
        has_audio: false,
        has_video: false,
        has_embed: false,
    }
}

#[derive(Serialize)]
struct PageData<'a> {
    items: Vec<Card<'a>>,
    page: i64,
    page_size: u16,
    total: usize,
    total_pages: usize,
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
        legacy_read::parameter(&query, "page", 1, i64::MAX, lang),
        legacy_read::parameter(&query, "page_size", 12, 100, lang),
    ];
    let [Ok(page), Ok(size)] = params else {
        let errors = params
            .into_iter()
            .filter_map(std::result::Result::err)
            .collect();
        return legacy_read::invalid_parameters(legacy, lang, errors);
    };
    let page_size = size as u16;
    let list = match s
        .discover(RecommendationRequest::Page { page, page_size }, &headers)
        .await
    {
        Ok(list) => list,
        Err(e) if legacy => return legacy_read::error(e, lang, vec![]),
        Err(e) => return e.response_in(lang),
    };
    let data = PageData {
        items: list.items.iter().map(|row| card(row, lang)).collect(),
        page,
        page_size,
        total: list.total,
        total_pages: list.total.div_ceil(usize::from(page_size)).max(1),
    };
    if legacy {
        Json(data).into_response()
    } else {
        ok(data).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn even_a_reader_without_history_bypasses_the_anonymous_draw() -> anyhow::Result<()> {
        let db = Database::connect("sqlite::memory:").await?;
        db.install("Site", "owner", "fixture").await?;
        for i in 1..=12 {
            let slug = format!("article-{i}");
            db.publish(&slug, &slug, "Text").await?;
        }
        let service = Service::new(
            db,
            String::new(),
            OnceLock::new(),
            tokio::sync::broadcast::channel(1).0,
        );
        let session = service
            .sessions
            .create(rosetta_auth::Identity { id: 1, version: 1 });
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            format!("rosetta_session={session}").parse()?,
        );
        let request = || RecommendationRequest::Page {
            page: 1,
            page_size: 12,
        };
        let ids =
            |list: RecommendationList| list.items.into_iter().map(|p| p.id).collect::<Vec<_>>();
        let plain = ids(service.discover(request(), &headers).await.unwrap());
        assert!(service.exploration.get(&()).await.is_none());
        service.exploration.insert((), Some(12)).await;
        let guest = HeaderMap::new();
        let explored = ids(service.discover(request(), &guest).await.unwrap());
        assert_ne!(explored, plain);
        assert_eq!(
            ids(service.discover(request(), &headers).await.unwrap()),
            plain
        );
        assert_eq!(
            ids(service.discover(request(), &guest).await.unwrap()),
            explored
        );
        Ok(())
    }
}
