//! Aggregate article reads and the public, time-decayed ranking.
use super::{Backend, Database, QueryBuilder, adjacent, likes::COUNT};
use anyhow::{Result, ensure};
use futures_util::TryStreamExt;
use std::cmp::Ordering;

#[derive(Debug, sqlx::FromRow, serde::Serialize, PartialEq, Eq)]
pub struct HotPost {
    pub id: i64,
    pub slug: String,
    pub title: String,
    pub excerpt: String,
    pub published_at: String,
    pub views: i64,
    pub likes_count: i64,
    pub comments_count: i64,
    #[serde(skip)]
    pub created_at: String,
    #[serde(skip)]
    pub word_count: i64,
}

impl HotPost {
    pub fn score(&self) -> i64 {
        points(self.views, self.likes_count, self.comments_count)
    }
}

fn points(views: i64, likes: i64, comments: i64) -> i64 {
    views
        .saturating_add(likes.saturating_mul(5))
        .saturating_add(comments.saturating_mul(3))
}

pub struct HotList {
    pub posts: Vec<HotPost>,
    /// Keep the article reachable from old bookmarks even below the fold.
    pub has_hot_slug: bool,
}

struct Rank {
    id: i64,
    recent: bool,
    score: f64,
    age_us: i64,
    points: i64,
}

impl Rank {
    fn new(id: i64, views: i64, likes: i64, comments: i64, age_us: i64, days: u16) -> Self {
        let hours = (age_us as f64 / 3_600_000_000.0).max(1.0);
        Self {
            id,
            recent: age_us <= i64::from(days) * 86_400_000_000,
            age_us,
            points: points(views, likes, comments),
            score: (views as f64 + 10.0 * likes as f64 + 20.0 * comments as f64)
                / (hours + 2.0).powf(1.8),
        }
    }

    fn compare_points(&self, other: &Self) -> Ordering {
        other
            .points
            .cmp(&self.points)
            .then_with(|| self.age_us.cmp(&other.age_us))
            .then_with(|| other.id.cmp(&self.id))
    }

    // The legacy service fills the entire window before considering older
    // articles. Its stable sort starts from ascending public row numbers.
    fn compare(&self, other: &Self) -> Ordering {
        other
            .recent
            .cmp(&self.recent)
            .then_with(|| other.score.total_cmp(&self.score))
            .then_with(|| self.id.cmp(&other.id))
    }
}

impl Database {
    /// Increment only the public article actually served, even on slug reuse.
    /// Reads do not change the editorial clock or invalidate an edit token.
    pub async fn record_view(&self, slug: &str, generation: i64) -> Result<bool> {
        let sql = format!(
            "UPDATE posts AS b SET views=b.views+1 FROM {}
             WHERE b.slug=$1 AND b.generation=$2 AND b.views < 9223372036854775807 AND {}",
            self.article_clock(),
            adjacent::VISIBLE
        );
        with_pool!(self, |pool| {
            Ok(sqlx::query(&sql)
                .bind(slug)
                .bind(generation)
                .execute(pool)
                .await?
                .rows_affected()
                == 1)
        })
    }

    /// Count the same visitor-visible rows as the ranking. The caller also
    /// checks the author's preferences before requesting these totals.
    pub async fn author_post_totals(&self, id: i64) -> Result<(i64, i64)> {
        let sql = format!(
            "SELECT COUNT(*),CAST(COALESCE(SUM(b.views),0) AS BIGINT) {}
             WHERE b.author_id=$1 AND {}",
            self.article_source(),
            adjacent::VISIBLE
        );
        with_pool!(self, |pool| {
            Ok(sqlx::query_as(&sql).bind(id).fetch_one(pool).await?)
        })
    }

    // Both ranked lists use microseconds for scoring and UTC seconds for display.
    pub(super) fn ranking_times(&self) -> (&'static str, &'static str) {
        match self.0 {
            Backend::Sqlite(_) => (
                "(unixepoch(substr(clock.cutoff,1,19))-unixepoch(substr(b.published_at,1,19)))*1000000
                  + CAST(substr(clock.cutoff,21,3) AS BIGINT)*1000
                  - CAST(substr(b.published_at || '0000000',21,6) AS BIGINT)",
                "substr(b.published_at,1,19)",
            ),
            Backend::Postgres(_) => (
                "CAST(EXTRACT(EPOCH FROM (clock.cutoff-b.published_at))*1000000 AS BIGINT)",
                "to_char(b.published_at AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI:SS')",
            ),
        }
    }

    /// Stream only ranking inputs. Keep at most 50 positions and fetch their
    /// public summaries together within the same read snapshot.
    pub async fn hot_posts(&self, limit: u8, days: u16) -> Result<HotList> {
        ensure!(
            (1..=50).contains(&limit) && (1..=365).contains(&days),
            "invalid hot list bounds"
        );
        self.leaders(limit, days, Rank::compare).await
    }

    /// The legacy period is a response label. All four boards rank lifetime
    /// engagement, then most recent publication, without a freshness window.
    pub async fn ranked_posts(&self, limit: u8) -> Result<HotList> {
        ensure!((1..=50).contains(&limit), "invalid ranking limit");
        self.leaders(limit, 0, Rank::compare_points).await
    }

    async fn leaders(
        &self,
        limit: u8,
        days: u16,
        compare: fn(&Rank, &Rank) -> Ordering,
    ) -> Result<HotList> {
        let limit = usize::from(limit);
        let comments = crate::comments::public_count();
        let (age, published) = self.ranking_times();
        let source = self.article_source();
        let visible = adjacent::VISIBLE;
        let inputs = format!(
            "SELECT b.id,b.views,{COUNT},{comments},{age},b.slug='hot' {source} WHERE {visible}"
        );
        with_pool!(self, |pool| {
            let mut tx = pool.begin_with(self.read_snapshot()).await?;
            let mut best: Vec<Rank> = Vec::with_capacity(limit);
            let mut has_hot_slug = false;
            {
                let mut rows =
                    sqlx::query_as::<_, (i64, i64, i64, i64, i64, bool)>(&inputs).fetch(&mut *tx);
                while let Some((id, views, likes, count, age_us, hot)) = rows.try_next().await? {
                    has_hot_slug |= hot;
                    let row = Rank::new(id, views, likes, count, age_us, days);
                    let pos = best.partition_point(|r| compare(r, &row).is_lt());
                    if pos < limit {
                        if best.len() == limit {
                            best.pop();
                        }
                        best.insert(pos, row);
                    }
                }
            }
            let mut posts = Vec::new();
            if !best.is_empty() {
                let mut query = QueryBuilder::new(format!(
                    "SELECT b.id,b.slug,b.title,b.excerpt,b.views,k.created_at,b.word_count,{comments} AS comments_count,{COUNT} AS likes_count,{published} AS published_at
                     {source} JOIN post_keys k ON k.slug=b.slug WHERE {visible} AND b.id IN ("
                ));
                let mut ids = query.separated(",");
                for row in &best {
                    ids.push_bind(row.id);
                }
                query.push(")");
                posts = query
                    .build_query_as::<HotPost>()
                    .fetch_all(&mut *tx)
                    .await?;
                posts.sort_unstable_by_key(|post| best.iter().position(|r| r.id == post.id));
            }
            tx.commit().await?;
            Ok(HotList {
                posts,
                has_hot_slug,
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Rank;

    #[test]
    fn inclusive_window_precedes_score_then_public_id() {
        let day = 86_400_000_000;
        let mut rows = [
            Rank::new(1, 1_000_000, 0, 0, day + 1, 1),
            Rank::new(2, 0, 0, 0, day, 1),
            Rank::new(3, 0, 0, 0, 0, 1),
            Rank::new(4, 2, 0, 0, 3_600_000_000, 1),
            Rank::new(5, 2, 0, 0, 0, 1),
            Rank::new(6, 30, 0, 0, day, 1),
            Rank::new(7, 300, 0, 0, day, 1),
        ];
        rows.sort_unstable_by(Rank::compare);
        assert_eq!(rows.map(|r| r.id), [7, 4, 5, 6, 2, 3, 1]);
    }
}
