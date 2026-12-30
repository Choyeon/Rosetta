//! One ranking for article HTML and both public API contracts.
use super::*;
use rosetta_database::{
    ArticleHead, Candidate, PostLink, PublicRevision, PublicSnapshot, heat_score,
};
use tokio::sync::Semaphore;

mod rank;

struct Corpus {
    rows: Arc<[Candidate]>,
    // Excludes the anchor. The anonymous snapshot supplies newer view totals.
    engagement: Vec<(i64, i64, i64, i64)>,
    text: Arc<[f64]>,
}

fn weight(rows: &[Candidate]) -> u32 {
    rows.iter()
        .map(|r| {
            std::mem::size_of::<Candidate>()
                + r.slug.len()
                + r.title.len()
                + r.excerpt.len()
                + r.published_at.len()
                + 40
        })
        .sum::<usize>()
        .max(512) as u32
}

pub(super) struct Recommendations {
    html: Cache<(PublicRevision, String), Arc<Corpus>>,
    // Each vector follows the exact ordered corpus, excluding its anchor.
    // Never cache the final order: reads, likes and comment moderation don't change revisions.
    text: Cache<Arc<[Candidate]>, Arc<[f64]>>,
    jobs: Arc<Semaphore>,
}

impl Default for Recommendations {
    fn default() -> Self {
        Self {
            html: Cache::builder()
                .max_capacity(8 * 1024 * 1024)
                .weigher(|_, corpus: &Arc<Corpus>| weight(&corpus.rows))
                .time_to_live(Duration::from_secs(30))
                .build(),
            text: Cache::builder()
                .max_capacity(8 * 1024 * 1024)
                .weigher(|rows: &Arc<[Candidate]>, _| weight(rows))
                .time_to_live(Duration::from_secs(300))
                .build(),
            jobs: Arc::new(Semaphore::new(2)),
        }
    }
}

#[derive(Serialize)]
struct Card {
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    slug: String,
    title: String,
    excerpt: String,
    published_at: String,
}

impl Recommendations {
    pub(super) fn clear(&self) {
        self.html.invalidate_all();
        self.text.invalidate_all();
    }

    async fn compute(&self, db: &Database, rows: Arc<[Candidate]>) -> Result<Arc<[f64]>> {
        let permit = self
            .jobs
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| Failure::Internal)?;
        let bodies = db.similar_bodies(&rows).await?.ok_or(Failure::Stale)?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            rank::text_scores(&rows, bodies).into()
        })
        .await
        .map_err(|_| Failure::Internal)
    }

    async fn corpus(
        &self,
        db: &Database,
        slug: &str,
        legacy: bool,
        limit: u8,
    ) -> Result<Arc<Corpus>> {
        let pool = db.similar_pool(slug, legacy, limit).await?;
        if pool.is_empty() {
            return Err(Failure::Missing);
        }
        let engagement = pool
            .iter()
            .skip(1)
            .map(|r| (r.id, r.views, r.likes_count, r.comments_count))
            .collect();
        let rows: Arc<[Candidate]> = pool.into_iter().map(|row| row.candidate).collect();
        let text = if rows.len() == 1 {
            Arc::default()
        } else {
            self.text
                .try_get_with(rows.clone(), self.compute(db, rows.clone()))
                .await
                .map_err(|e| *e)?
        };
        Ok(Arc::new(Corpus {
            rows,
            engagement,
            text,
        }))
    }

    async fn select<T>(
        &self,
        db: &Database,
        slug: &str,
        legacy: bool,
        limit: u8,
        article: Option<(&ArticleHead, Option<PublicSnapshot>)>,
        project: impl Fn(&Candidate) -> T,
    ) -> Result<Vec<T>> {
        let snapshot = article.as_ref().and_then(|(_, s)| s.as_ref());
        let load = self.corpus(db, slug, legacy, limit);
        let corpus = if let Some(s) = snapshot {
            // Only HTML uses this cache, with exact slug addressing and limit 6.
            self.html
                .try_get_with((s.revision, slug.to_owned()), load)
                .await
                .map_err(|e| *e)?
        } else {
            load.await?
        };
        let rows = &corpus.rows;
        if article
            .as_ref()
            .is_some_and(|(head, _)| !rows[0].matches(head))
        {
            return Err(Failure::Stale);
        }
        let heat: Vec<_> = corpus
            .engagement
            .iter()
            .map(|&(id, views, likes, comments)| {
                heat_score(
                    snapshot.map_or(views, |s| s.views(id, views)),
                    likes,
                    comments,
                )
            })
            .collect();
        Ok(rank::order(rows, &corpus.text, &heat)
            .into_iter()
            .take(usize::from(limit))
            .map(|i| project(&rows[i]))
            .collect())
    }

    pub(super) async fn links(
        &self,
        db: &Database,
        slug: &str,
        head: &ArticleHead,
        snapshot: Option<PublicSnapshot>,
    ) -> Result<Vec<PostLink>> {
        self.select(db, slug, false, 6, Some((head, snapshot)), |row| PostLink {
            slug: row.slug.clone(),
            title: row.title.clone(),
        })
        .await
    }
}

pub(super) async fn fetch(
    State(s): State<App>,
    uri: axum::http::Uri,
    Path(slug): Path<String>,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    let lang = public::query_language(&query, &headers);
    respond(
        &s,
        &slug,
        uri.path().starts_with("/api/blog/"),
        &query,
        lang,
    )
    .await
}

pub(super) async fn respond(
    s: &Service,
    slug: &str,
    legacy: bool,
    query: &[(String, String)],
    lang: Lang,
) -> Response {
    // Parse limit after selecting the language so extractor errors don't
    // bypass the localized JSON error contract.
    let mut limits = query
        .iter()
        .filter(|(k, _)| k == "limit")
        .map(|(_, v)| v.as_str());
    let Some(limit) = limits
        .next()
        .unwrap_or("5")
        .parse::<u8>()
        .ok()
        .filter(|v| (1..=20).contains(v) && limits.next().is_none())
    else {
        return Failure::InvalidSimilarLimit.response_in(lang);
    };
    if !articles::valid_slug(slug) {
        return if legacy {
            Failure::Invalid
        } else {
            Failure::Missing
        }
        .response_in(lang);
    }
    match s
        .recommendations
        .select(&s.db, slug, legacy, limit, None, |row| Card {
            id: legacy.then(|| row.slug.clone()),
            slug: row.slug.clone(),
            title: row.title.clone(),
            excerpt: row.excerpt.clone(),
            published_at: row.published_at.clone(),
        })
        .await
    {
        Ok(cards) if legacy => Json(cards).into_response(),
        Ok(cards) => ok(cards).into_response(),
        Err(Failure::Missing) if legacy => Json(Vec::<Card>::new()).into_response(),
        Err(e) => e.response_in(lang),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn similar_cached_text_skips_workers_and_failure_omits_only_the_section()
    -> anyhow::Result<()> {
        let db = Database::connect("sqlite::memory:").await?;
        db.install("Notes", "owner", "fixture").await?;
        assert!(db.publish("anchor", "Anchor", "Read this").await?);
        assert!(db.publish("near", "Near", "Other text").await?);
        assert!(db.publish("second", "Second", "Other text").await?);
        let service = Service::new(
            db,
            String::new(),
            OnceLock::from("Notes".to_owned()),
            tokio::sync::broadcast::channel(1).0,
        );
        let app = Arc::new(service);
        let head = app.db.article_page_head("anchor").await?.unwrap();
        let links = || app.recommendations.links(&app.db, "anchor", &head, None);
        assert_eq!(links().await.unwrap()[0].title, "Second");
        // Even with the worker unavailable the same corpus can be ranked
        // afresh, including in a language without a cached document.
        app.recommendations.jobs.close();
        let generation = app.db.article_head("near").await?.unwrap().generation;
        assert!(app.db.record_view("near", generation).await?);
        assert_eq!(links().await.unwrap()[0].title, "Near");
        let page = |lang| {
            public::detail(
                State(app.clone()),
                Extension(lang),
                Path("anchor".into()),
                HeaderMap::new(),
                Method::GET,
            )
        };
        let html = |response: Response| async move {
            assert_eq!(response.status(), Status::OK);
            String::from_utf8(
                axum::body::to_bytes(response.into_body(), 1 << 20)
                    .await
                    .unwrap()
                    .to_vec(),
            )
            .unwrap()
        };
        assert!(html(page(Lang::En).await).await.contains("related-posts"));
        assert!(html(page(Lang::Ja).await).await.contains("related-posts"));
        assert!(app.db.update("near", "Near", "Revised").await?);
        assert!(matches!(links().await, Err(Failure::Internal)));
        let degraded = html(page(Lang::En).await).await;
        assert!(degraded.contains("Read this") && degraded.contains("post-navigation"));
        assert!(!degraded.contains("related-posts"));
        assert!(app.db.withdraw("near", "base", None).await?);
        assert!(app.db.withdraw("second", "base", None).await?);
        assert!(links().await.unwrap().is_empty());
        assert!(app.db.delete("anchor").await?);
        assert!(app.db.publish("anchor", "Replacement", "Different").await?);
        assert!(matches!(links().await, Err(Failure::Stale)));
        Ok(())
    }
}
