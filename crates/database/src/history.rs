//! Private last-read records. The public view counter is independent.
use anyhow::{Result, ensure};
use sqlx::{FromRow, Row};
use time::{OffsetDateTime, macros::format_description};

use super::{Backend, Database, Term, User, adjacent};

#[derive(Clone, Copy)]
pub enum ReadingTarget<'a> {
    Id(i64),
    /// A browser report can additionally require the publication it rendered.
    Slug(&'a str, Option<i64>),
}

#[derive(Debug)]
pub struct HistoryEntry {
    pub id: i64,
    pub viewed_at: String,
    pub post_id: i64,
    pub slug: String,
    pub title: String,
    pub views: i64,
    pub word_count: i64,
    pub category: Option<Term>,
}

pub struct HistoryPage {
    pub items: Vec<HistoryEntry>,
    pub total: i64,
    pub total_pages: i64,
}

// The history index orders these fixed-width UTC strings lexicographically.
pub(super) fn timestamp(at: OffsetDateTime) -> Result<String> {
    Ok(at.format(format_description!(
        "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:9]Z"
    ))?)
}

impl ReadingTarget<'_> {
    pub(super) fn anchor(self) -> &'static str {
        match self {
            Self::Id(_) => "b.id=$4",
            Self::Slug(..) => "b.slug=$4",
        }
    }
}

impl Database {
    // The list and recommendation inputs must agree on identity and visibility.
    pub(super) fn visible_history(&self) -> String {
        format!(
            "SELECT h.id,h.post_id,h.viewed_at,b.slug {}
             JOIN reading_history h ON h.post_id=b.id
             JOIN users u ON u.id=h.user_id
             WHERE u.id=$1 AND u.session_version=$2 AND u.is_active AND NOT u.is_banned AND {}",
            self.article_source(),
            adjacent::VISIBLE
        )
    }

    /// Insert or refresh without changing the editor clock or public counters.
    pub async fn record_reading(&self, reader: &User, target: ReadingTarget<'_>) -> Result<bool> {
        Ok(self
            .record_reading_with_likes(reader, target)
            .await?
            .is_some())
    }

    /// A failed snapshot must also roll back the reading. Keep the publication
    /// lock until both operations finish, even if its address is later reused.
    pub async fn record_reading_with_likes(
        &self,
        reader: &User,
        target: ReadingTarget<'_>,
    ) -> Result<Option<super::LikeState>> {
        let anchor = target.anchor();
        // A recycler takes FOR UPDATE before moving the history. Serialize
        // against it before inserting, including on the conflict/update path.
        let lock = match self.0 {
            Backend::Sqlite(_) => "",
            Backend::Postgres(_) => "FOR SHARE OF b,u",
        };
        let sql = format!(
            "INSERT INTO reading_history(user_id, post_id, viewed_at)
             SELECT u.id,b.id,$3 {} CROSS JOIN users u
             WHERE u.id=$1 AND u.session_version=$2 AND u.is_active AND NOT u.is_banned
               AND {anchor} AND (CAST($5 AS BIGINT) IS NULL OR b.generation=$5)
               AND {} {lock}
             ON CONFLICT(post_id,user_id) DO UPDATE SET viewed_at=
               CASE WHEN excluded.viewed_at>reading_history.viewed_at THEN excluded.viewed_at
                    ELSE reading_history.viewed_at END RETURNING post_id",
            self.article_source(),
            adjacent::VISIBLE
        );
        let now = timestamp(OffsetDateTime::now_utc())?;
        with_pool!(self, |pool| {
            let query = sqlx::query(&sql)
                .bind(reader.id)
                .bind(reader.session_version)
                .bind(&now);
            let query = match target {
                ReadingTarget::Id(id) => query.bind(id).bind(None::<i64>),
                ReadingTarget::Slug(slug, generation) => query.bind(slug).bind(generation),
            };
            let mut tx = pool.begin().await?;
            let Some(row) = query.fetch_optional(&mut *tx).await? else {
                tx.rollback().await?;
                return Ok(None);
            };
            let state = sqlx::query_as(super::likes::STATE)
                .bind(row.try_get::<i64, _>("post_id")?)
                .bind(reader.id)
                .fetch_one(&mut *tx)
                .await?;
            tx.commit().await?;
            Ok(Some(state))
        })
    }

    /// Count and page at one publication cutoff, including for an empty or
    /// out-of-range page. Only hydrate the selected titles and categories.
    pub async fn reading_history(
        &self,
        reader: &User,
        page: i64,
        size: i64,
    ) -> Result<HistoryPage> {
        ensure!(
            page > 0 && (1..=100).contains(&size),
            "invalid history window"
        );
        let offset = (page - 1).saturating_mul(size);
        let sql = format!(
            "WITH visible AS ({}), selected AS (
                SELECT * FROM visible ORDER BY viewed_at DESC,id DESC LIMIT $3 OFFSET $4
             )
             SELECT totals.n,h.id,h.viewed_at,h.post_id,p.slug AS post_slug,p.title,p.views,p.word_count,
                    t.slug,t.name,t.name_en,t.name_ja,t.name_zh_hant
             FROM (SELECT COUNT(*) AS n FROM visible) totals
             LEFT JOIN selected h ON TRUE
             LEFT JOIN posts p ON p.id=h.post_id
             LEFT JOIN post_terms a ON a.post_slug=p.slug AND a.kind='category'
             LEFT JOIN terms t ON t.kind=a.kind AND t.slug=a.term_slug
             ORDER BY h.viewed_at DESC,h.id DESC",
            self.visible_history()
        );
        with_pool!(self, |pool| {
            let rows = sqlx::query(&sql)
                .bind(reader.id)
                .bind(reader.session_version)
                .bind(size)
                .bind(offset)
                .fetch_all(pool)
                .await?;
            let mut total = 0;
            let mut items = Vec::with_capacity(rows.len());
            for row in rows {
                total = row.try_get("n")?;
                let Some(id) = row.try_get::<Option<i64>, _>("id")? else {
                    continue;
                };
                let category = row
                    .try_get::<Option<&str>, _>("slug")?
                    .map(|_| Term::from_row(&row))
                    .transpose()?;
                items.push(HistoryEntry {
                    id,
                    viewed_at: row.try_get("viewed_at")?,
                    post_id: row.try_get("post_id")?,
                    slug: row.try_get("post_slug")?,
                    title: row.try_get("title")?,
                    views: row.try_get("views")?,
                    word_count: row.try_get("word_count")?,
                    category,
                });
            }
            Ok(HistoryPage {
                items,
                total,
                total_pages: total / size + i64::from(total % size != 0),
            })
        })
    }

    /// Clear even hidden and recycled rows so restoration cannot undo erasure.
    pub async fn clear_reading_history(&self, reader: &User) -> Result<()> {
        with_pool!(self, |pool| {
            sqlx::query("DELETE FROM reading_history WHERE user_id=$1 AND EXISTS (
                SELECT 1 FROM users WHERE id=$1 AND session_version=$2 AND is_active AND NOT is_banned)")
                .bind(reader.id).bind(reader.session_version).execute(pool).await?;
            Ok(())
        })
    }
}
