//! Score the visible population, then hydrate only the
//! chosen page (and, on the homepage, the main feed) in the same read snapshot.
use super::{Backend, Database, Post, QueryBuilder, User, adjacent, history, likes::COUNT, terms};
use anyhow::{Result, ensure};
use futures_util::TryStreamExt;
use rand::{Rng, SeedableRng, rngs::SmallRng};
use sqlx::Row;
use time::{Duration, OffsetDateTime};

/// Only anonymous rankings accept an exploration seed.
#[derive(Clone, Copy)]
pub enum RecommendationAudience<'a> {
    Anonymous(Option<u64>),
    Reader(&'a User),
}

pub enum RecommendationRequest {
    Page { page: i64, page_size: u16 },
    Home,
}

#[derive(Debug, sqlx::FromRow)]
pub struct RecommendedPost {
    pub id: i64,
    pub views: i64,
    pub likes_count: i64,
    pub comments_count: i64,
    #[sqlx(flatten)]
    pub post: Post,
}

pub struct RecommendationList {
    pub total: usize,
    pub items: Vec<RecommendedPost>,
    pub latest: Vec<Post>,
}

struct Rank {
    id: i64,
    score: f64,
}

/// Shared by discovery and related posts.
pub fn heat_score(views: i64, likes: i64, comments: i64) -> f64 {
    (0.45 * ((views.max(0) as f64).ln_1p() / 10_000_f64.ln())
        + 0.30 * ((likes.max(0) as f64).ln_1p() / 500_f64.ln())
        + 0.25 * ((comments.max(0) as f64).ln_1p() / 200_f64.ln()))
    .min(1.0)
}

fn score(views: i64, likes: i64, comments: i64, age_us: i64) -> f64 {
    let days = age_us.max(0) as f64 / 86_400_000_000.0;
    heat_score(views, likes, comments) + 0.25 * ((-0.06 * days).exp() + 0.05 * (-days / 30.0).exp())
}

fn preference_bonus(matched: i64, total: i64) -> f64 {
    if total == 0 {
        return 0.0;
    }
    0.20 * (matched as f64 / total as f64).min(1.0)
}

fn reading_window(now: OffsetDateTime) -> Result<(String, String)> {
    Ok((
        history::timestamp(now - Duration::days(30))?,
        history::timestamp(now)?,
    ))
}

// One draw per public id, independent of the query plan, pinning and page size.
fn jitter(id: i64, seed: Option<u64>) -> f64 {
    seed.map_or(0.0, |seed| {
        SmallRng::seed_from_u64(seed ^ id as u64).random_range(-0.05..=0.30)
    })
}

impl Rank {
    fn compare(&self, other: &Self) -> std::cmp::Ordering {
        other
            .score
            .total_cmp(&self.score)
            .then_with(|| self.id.cmp(&other.id))
    }
}

fn window(rows: &mut [Rank], page: i64, size: u16) -> &[Rank] {
    let size = usize::from(size);
    let start = usize::try_from(page - 1)
        .unwrap_or(usize::MAX)
        .saturating_mul(size);
    if start >= rows.len() {
        return &[];
    }
    // Avoid sorting a whole site or allocating an offset-sized buffer.
    if start > 0 {
        rows.select_nth_unstable_by(start, Rank::compare);
    }
    let rest = &mut rows[start..];
    if rest.len() > size {
        rest.select_nth_unstable_by(size, Rank::compare);
    }
    let len = size.min(rest.len());
    let slice = &mut rest[..len];
    slice.sort_unstable_by(Rank::compare);
    slice
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct Selection {
    total: usize,
    split: usize,
    requested: Vec<i64>,
}

impl Selection {
    fn new(mut latest: Vec<i64>, ranks: &mut [Rank], page: i64, size: u16, home: bool) -> Self {
        let total = ranks.len();
        let split = latest.len();
        let mut selected: Vec<_> = window(ranks, page, size)
            .iter()
            .map(|rank| rank.id)
            .filter(|id| !latest.contains(id))
            .collect();
        if home {
            selected.truncate(4);
            if selected.len() < 2 {
                selected.clear();
            }
        }
        latest.extend(selected);
        Self {
            total,
            split,
            requested: latest,
        }
    }
}

// SQLx needs the concrete driver here, just as for attach_terms!.
macro_rules! hydrate {
    ($db:expr, $tx:ident, $selection:expr) => {{
        let Selection { total, split, requested } = $selection;
        let (_, published) = $db.ranking_times();
        let source = $db.article_source();
        let visible = adjacent::VISIBLE;
        let mut cards = Vec::new();
        if !requested.is_empty() {
            let comments = crate::comments::public_count();
            let mut sql = QueryBuilder::new(format!(
                "SELECT b.id,b.views,{COUNT} AS likes_count,{comments} AS comments_count,b.slug,b.title,b.excerpt AS body,b.word_count,
                 b.generation,b.withdrawn,b.is_pinned,{published} AS published_at
                 {source} WHERE {visible} AND b.id IN ("
            ));
            let mut ids = sql.separated(",");
            for &id in &requested {
                ids.push_bind(id);
            }
            sql.push(")");
            cards = sql
                .build_query_as::<RecommendedPost>()
                .fetch_all(&mut *$tx)
                .await?;
            ensure!(cards.len() == requested.len(), "public selection changed");
            cards.sort_by_cached_key(|c| requested.iter().position(|&id| id == c.id));

            terms::attach_terms!(&mut *$tx, cards.iter_mut().map(|row| &mut row.post));
        }
        $tx.commit().await?;
        let items = if split == 0 {
            std::mem::take(&mut cards)
        } else {
            cards.split_off(split)
        };
        Ok(RecommendationList {
            total,
            items,
            latest: cards.into_iter().map(|c| c.post).collect(),
        })
    }};
}

#[derive(sqlx::FromRow)]
struct Input {
    id: i64,
    views: i64,
    likes_count: i64,
    comments_count: i64,
    age_us: i64,
}

impl Input {
    fn rank(&self, views: i64, seed: Option<u64>) -> Rank {
        Rank {
            id: self.id,
            score: score(views, self.likes_count, self.comments_count, self.age_us)
                + jitter(self.id, seed),
        }
    }
}

/// Anonymous scores have a one-second lifetime. Between external commits
/// only local view counts can increase, so only those ids can enter the top 8.
pub struct HomeRanking {
    inputs: std::collections::HashMap<i64, Input>,
    latest: Vec<i64>,
    best: Vec<i64>,
    seed: Option<u64>,
}

impl HomeRanking {
    pub fn select(&self, snapshot: &super::PublicSnapshot) -> Selection {
        let changed = snapshot.changed_ids().filter(|id| !self.best.contains(id));
        let mut ranks: Vec<_> = self
            .best
            .iter()
            .chain(changed)
            .filter_map(|id| self.inputs.get(id))
            .map(|row| row.rank(snapshot.views(row.id, row.views), self.seed))
            .collect();
        let mut selection = Selection::new(self.latest.clone(), &mut ranks, 1, 8, true);
        selection.total = self.inputs.len();
        selection
    }

    pub fn weight(&self) -> u32 {
        u32::try_from(self.inputs.capacity().saturating_mul(64))
            .unwrap_or(u32::MAX)
            .max(512)
    }
}

impl Database {
    pub async fn home_ranking(&self, seed: Option<u64>) -> Result<HomeRanking> {
        let Backend::Sqlite(pool) = &self.0 else {
            anyhow::bail!("SQLite snapshot required")
        };
        let sql = self.ranking_inputs(RecommendationAudience::Anonymous(seed), true);
        let mut rows = sqlx::query_as::<_, Input>(&sql).fetch(pool);
        let mut inputs = std::collections::HashMap::new();
        let mut latest = Vec::new();
        let mut ranks = Vec::new();
        while let Some(row) = rows.try_next().await? {
            if latest.len() < 20 {
                latest.push(row.id);
            }
            ranks.push(row.rank(row.views, seed));
            inputs.insert(row.id, row);
        }
        let best = window(&mut ranks, 1, 8).iter().map(|r| r.id).collect();
        Ok(HomeRanking {
            inputs,
            latest,
            best,
            seed,
        })
    }

    pub async fn home_cards(&self, selection: Selection) -> Result<RecommendationList> {
        let Backend::Sqlite(pool) = &self.0 else {
            anyhow::bail!("SQLite snapshot required")
        };
        let mut tx = pool.begin().await?;
        hydrate!(self, tx, selection)
    }

    fn ranking_inputs(&self, audience: RecommendationAudience<'_>, home: bool) -> String {
        let (age, _) = self.ranking_times();
        let source = self.article_source();
        let visible = adjacent::VISIBLE;
        let order = if home {
            "ORDER BY b.is_pinned DESC,b.published_at DESC,b.id DESC"
        } else {
            ""
        };
        let comments = crate::comments::public_count();
        let fields = format!(
            "b.id,b.views,{COUNT} AS likes_count,{comments} AS comments_count,{age} AS age_us"
        );
        if let RecommendationAudience::Anonymous(_) = audience {
            return format!("SELECT {fields} {source} WHERE {visible} {order}");
        }
        // Each live (reader, post) and each (post, tag) is unique. Count
        // occurrences before joining to candidates so popular tags don't
        // multiply the denominator or duplicate posts across pages. CROSS JOIN
        // keeps preferences first on SQLite: an empty set skips all tag probes.
        let history = self.visible_history();
        format!(
            "WITH recent AS ({history}),
             preferences AS (
                SELECT t.term_slug,COUNT(*) AS hits FROM recent r
                JOIN post_terms t ON t.post_slug=r.slug AND t.kind='tag'
                WHERE r.viewed_at BETWEEN $3 AND $4
                GROUP BY t.term_slug
             ), matches AS (
                SELECT t.post_slug,CAST(SUM(p.hits) AS BIGINT) AS matched
                FROM preferences p CROSS JOIN post_terms t
                WHERE t.kind='tag' AND t.term_slug=p.term_slug
                GROUP BY t.post_slug
             )
             SELECT {fields},COALESCE(m.matched,0) AS matched,
                    (SELECT CAST(COALESCE(SUM(hits),0) AS BIGINT) FROM preferences) AS total
             {source} LEFT JOIN matches m ON m.post_slug=b.slug
             WHERE {visible} {order}"
        )
    }

    /// The homepage excludes its actual first 20 posts *after* taking the
    /// first 8 recommendations. Both ids and slugs are unique in this snapshot.
    pub async fn recommended_posts(
        &self,
        request: RecommendationRequest,
        audience: RecommendationAudience<'_>,
    ) -> Result<RecommendationList> {
        let (page, size, home) = match request {
            RecommendationRequest::Page { page, page_size } => (page, page_size, false),
            RecommendationRequest::Home => (1, 8, true),
        };
        ensure!(
            page > 0 && (1..=100).contains(&size),
            "invalid recommendation page"
        );
        let inputs = self.ranking_inputs(audience, home);
        with_pool!(self, |pool| {
            let mut tx = pool.begin_with(self.read_snapshot()).await?;
            let mut latest = Vec::new();
            let mut ranks = Vec::new();
            {
                let mut query = sqlx::query(&inputs);
                if let RecommendationAudience::Reader(reader) = audience {
                    let (start, end) = reading_window(OffsetDateTime::now_utc())?;
                    query = query
                        .bind(reader.id)
                        .bind(reader.session_version)
                        .bind(start)
                        .bind(end);
                }
                let mut rows = query.fetch(&mut *tx);
                while let Some(row) = rows.try_next().await? {
                    let id = row.try_get("id")?;
                    let bonus = match audience {
                        RecommendationAudience::Anonymous(seed) => jitter(id, seed),
                        RecommendationAudience::Reader(_) => {
                            preference_bonus(row.try_get("matched")?, row.try_get("total")?)
                        }
                    };
                    if home && latest.len() < 20 {
                        latest.push(id);
                    }
                    ranks.push(Rank {
                        id,
                        score: score(
                            row.try_get("views")?,
                            row.try_get("likes_count")?,
                            row.try_get("comments_count")?,
                            row.try_get("age_us")?,
                        ) + bonus,
                    });
                }
            }
            let selection = Selection::new(latest, &mut ranks, page, size, home);
            drop(ranks);
            hydrate!(self, tx, selection)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_heat_clamps_the_sum_after_log_scaling() {
        assert_eq!(heat_score(-1, -1, -1), 0.0);
        assert!((heat_score(0, 0, 199) - 0.25).abs() < 1e-12);
        assert!((heat_score(9999, 499, 199) - 1.0).abs() < 1e-12);
        assert!((heat_score(9999, 499, 0) - 0.75).abs() < 1e-12);
        assert!((heat_score(99_999_999, 0, 0) - 0.90).abs() < 1e-12);
        assert_eq!(heat_score(99_999_999, 499, 0), 1.0);
        assert!(heat_score(0, 1, 0) < heat_score(1, 0, 0));
        assert!(heat_score(1, 0, 0) < heat_score(0, 2, 0));
    }

    #[test]
    fn anonymous_heat_decay_and_exploration_keep_their_original_weights() {
        assert_eq!(score(0, 0, 0, 0), 0.2625);
        let day = 86_400_000_000;
        let expected = 0.45 + 0.25 * ((-1.8_f64).exp() + 0.05 * (-1.0_f64).exp());
        assert!((score(9999, 0, 0, 30 * day) - expected).abs() < 1e-12);
        assert!((score(0, 499, 0, 0) - 0.5625).abs() < 1e-12);
        assert_eq!(score(i64::MAX, 0, 0, -1), 1.2625);
        let draws: Vec<_> = (1..=100).map(|id| jitter(id, Some(12))).collect();
        assert!(draws.iter().all(|v| (-0.05..=0.30).contains(v)));
        assert!(draws.iter().any(|&v| v < 0.0) && draws.iter().any(|&v| v > 0.25));
    }

    #[test]
    fn preference_shares_scale_to_twenty_percent() {
        assert_eq!(preference_bonus(0, 0), 0.0);
        assert_eq!(preference_bonus(0, 5), 0.0);
        assert!((preference_bonus(2, 3) - 0.20 * 2.0 / 3.0).abs() < 1e-12);
        assert_eq!(preference_bonus(3, 3), 0.20);
        assert_eq!(preference_bonus(4, 3), 0.20);
    }

    #[tokio::test]
    async fn history_endpoints_are_inclusive_at_nanosecond_precision() -> Result<()> {
        let db = Database::connect("sqlite::memory:").await?;
        db.install("Notes", "owner", "fixture").await?;
        let owner = db.user(1).await?.unwrap();
        db.create_term(
            crate::Kind::Tag,
            &crate::Term {
                slug: "tag".into(),
                name: "Tag".into(),
                ..Default::default()
            },
        )
        .await?;
        db.publish_with_terms("source", "Source", "Body", None, Some(&["tag".into()]))
            .await?;
        let Backend::Sqlite(pool) = &db.0 else {
            unreachable!()
        };
        let sql = db.ranking_inputs(RecommendationAudience::Reader(&owner), false);
        let now = time::macros::datetime!(2024-03-30 00:00:00.123456789 UTC);
        let (start, end) = reading_window(now)?;
        for (at, expected) in [
            ("2024-02-29T00:00:00.123456788Z", 0_i64),
            ("2024-02-29T00:00:00.123456789Z", 1),
            ("2024-03-30T00:00:00.123456789Z", 1),
            ("2024-03-30T00:00:00.123456790Z", 0),
        ] {
            sqlx::query(
                "INSERT OR REPLACE INTO reading_history(user_id,post_id,viewed_at) VALUES(1,1,$1)",
            )
            .bind(at)
            .execute(pool)
            .await?;
            let row = sqlx::query(&sql)
                .bind(owner.id)
                .bind(owner.session_version)
                .bind(&start)
                .bind(&end)
                .fetch_one(pool)
                .await?;
            assert_eq!(row.try_get::<i64, _>("matched")?, expected, "{at}");
            assert_eq!(row.try_get::<i64, _>("total")?, expected, "{at}");
        }
        Ok(())
    }
}
