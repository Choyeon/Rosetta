//! Private working copies for new and published posts.

use anyhow::{Result, ensure};
use serde::Serialize;

use super::{Backend, Database, Kind, PostSelection, SeriesPlacement, Write, terms};

pub(super) const NEXT_VERSION: &str =
    "UPDATE draft_clock SET version = version + 1 WHERE id = 1 RETURNING version";

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct DraftSummary {
    pub slug: String,
    pub title: String,
    pub version: i64,
    pub base_version: Option<String>,
    pub saved_at: String,
    pub scheduled_at: Option<String>,
    pub withdrawn: bool,
    #[serde(skip)]
    pub generation: i64,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct StoredDraft {
    pub slug: String,
    pub title: String,
    pub body: String,
    pub version: i64,
    pub base_version: Option<String>,
    pub saved_at: String,
    pub scheduled_at: Option<String>,
    pub withdrawn: bool,
    #[sqlx(skip)]
    pub category: Option<String>,
    #[sqlx(skip)]
    pub tags: Vec<String>,
    pub series_id: Option<i64>,
    pub series_order: i64,
}

/// A complete editor snapshot. An absent category clears the selection.
#[derive(Debug, Clone)]
pub struct DraftInput<'a> {
    pub slug: &'a str,
    pub title: &'a str,
    pub body: &'a str,
    pub category: Option<&'a str>,
    pub tags: &'a [String],
    /// The published version reviewed by the editor, absent on a new post.
    pub base_version: Option<&'a str>,
}

impl Database {
    /// Check the working copy without fetching a second article body or its terms.
    pub async fn draft_version(&self, slug: &str) -> Result<Option<i64>> {
        with_pool!(self, |pool| {
            Ok(
                sqlx::query_scalar("SELECT version FROM post_drafts WHERE slug = $1")
                    .bind(slug)
                    .fetch_optional(pool)
                    .await?,
            )
        })
    }

    pub async fn draft_count(&self) -> Result<i64> {
        self.draft_count_for(None).await
    }

    pub async fn draft_count_for(&self, author: Option<i64>) -> Result<i64> {
        with_pool!(self, |pool| {
            Ok(sqlx::query_scalar("SELECT COUNT(*) FROM post_drafts WHERE (CAST($1 AS BIGINT) IS NULL OR author_id=$1)").bind(author)
                .fetch_one(pool)
                .await?)
        })
    }

    pub async fn drafts(&self, limit: i64, offset: i64) -> Result<Vec<DraftSummary>> {
        self.drafts_for(None, limit, offset).await
    }

    pub async fn drafts_for(
        &self,
        author: Option<i64>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<DraftSummary>> {
        ensure!(limit > 0 && offset >= 0, "invalid draft window");
        with_pool!(self, |pool| {
            Ok(sqlx::query_as(
                "SELECT d.slug, d.title, d.version, d.base_version, d.saved_at, d.scheduled_at,
                        COALESCE(p.withdrawn, FALSE) AS withdrawn, COALESCE(p.generation, 0) AS generation
                 FROM post_drafts d LEFT JOIN posts p ON p.slug = d.post_slug
                 WHERE (CAST($3 AS BIGINT) IS NULL OR d.author_id=$3) ORDER BY d.version DESC, d.slug LIMIT $1 OFFSET $2",
            )
            .bind(limit)
            .bind(offset).bind(author)
            .fetch_all(pool)
            .await?)
        })
    }

    /// Read the body once, with selections from the same database snapshot.
    pub async fn draft(&self, slug: &str) -> Result<Option<StoredDraft>> {
        with_pool!(self, |pool| {
            let mut tx = pool.begin_with(self.read_snapshot()).await?;
            let mut draft = sqlx::query_as::<_, StoredDraft>(
                "SELECT d.slug, d.title, d.body, d.series_id, CASE WHEN d.series_id IS NULL THEN 0 ELSE d.series_order END AS series_order, d.version, d.base_version, d.saved_at, d.scheduled_at,
                        COALESCE(p.withdrawn, FALSE) AS withdrawn
                 FROM post_drafts d LEFT JOIN posts p ON p.slug = d.post_slug WHERE d.slug = $1",
            )
            .bind(slug)
            .fetch_optional(&mut *tx)
            .await?;
            if let Some(row) = &mut draft {
                let assignments = sqlx::query_as::<_, (String, String)>(
                    "SELECT kind, term_slug FROM draft_terms WHERE post_slug = $1 ORDER BY kind, term_slug",
                )
                .bind(slug)
                .fetch_all(&mut *tx)
                .await?;
                for (kind, term) in assignments {
                    if kind == Kind::Category.key() {
                        row.category = Some(term);
                    } else {
                        row.tags.push(term);
                    }
                }
            }
            tx.commit().await?;
            Ok(draft)
        })
    }

    /// Create with no expected version, or replace exactly the version read.
    /// Returns the next version, or None on conflict. The service checks the
    /// published content hash before accepting a new base version.
    pub async fn save_draft(
        &self,
        input: DraftInput<'_>,
        expected: Option<i64>,
    ) -> Result<Option<i64>> {
        self.save_draft_as(1, input, expected).await
    }

    pub async fn save_draft_as(
        &self,
        author: i64,
        input: DraftInput<'_>,
        expected: Option<i64>,
    ) -> Result<Option<i64>> {
        self.save_draft_in_series(author, input, expected, None)
            .await
    }

    pub async fn save_draft_in_series(
        &self,
        author: i64,
        input: DraftInput<'_>,
        expected: Option<i64>,
        series: Option<SeriesPlacement>,
    ) -> Result<Option<i64>> {
        let DraftInput {
            slug,
            title,
            body,
            category,
            tags,
            base_version,
        } = input;
        ensure!(!slug.trim().is_empty(), "empty draft slug");
        let (find_post, now) = match self.0 {
            Backend::Sqlite(_) => (
                "SELECT author_id FROM posts WHERE slug = $1",
                "CURRENT_TIMESTAMP",
            ),
            Backend::Postgres(_) => (
                "SELECT author_id FROM posts WHERE slug = $1 FOR KEY SHARE",
                "to_char(clock_timestamp() AT TIME ZONE 'UTC', 'YYYY-MM-DD HH24:MI:SS')",
            ),
        };
        let sql = if expected.is_some() {
            format!(
                "UPDATE post_drafts SET title = $2, body = $3, base_version = $4, version = $5,
                 scheduled_at = NULL, saved_at = {now} WHERE slug = $1 AND version = $6"
            )
        } else {
            format!(
                "INSERT INTO post_drafts (slug, title, body, base_version, version, post_slug, author_id, saved_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, {now}) ON CONFLICT (slug) DO NOTHING"
            )
        };
        with_pool!(self, |pool| {
            let mut tx = pool.begin().await?;
            // Reserve a version before reading. This is also SQLite's write
            // lock and excludes a direct publish while the slug is unclaimed.
            let version: i64 = sqlx::query_scalar(NEXT_VERSION).fetch_one(&mut *tx).await?;
            let owner: Option<i64> = sqlx::query_scalar(find_post)
                .bind(slug)
                .fetch_optional(&mut *tx)
                .await?;
            let published = owner.is_some();
            if published != base_version.is_some() {
                tx.rollback().await?;
                return Ok(None);
            }
            let query = sqlx::query(&sql)
                .bind(slug)
                .bind(title)
                .bind(body)
                .bind(base_version)
                .bind(version);
            let query = match expected {
                Some(expected) => query.bind(expected),
                None => query
                    .bind(base_version.map(|_| slug))
                    .bind(owner.unwrap_or(author)),
            };
            if query.execute(&mut *tx).await?.rows_affected() == 0 {
                tx.rollback().await?;
                return Ok(None);
            }
            terms::replace_terms!(
                tx,
                "draft_terms",
                slug,
                Some(category.unwrap_or_default()),
                Some(tags)
            );
            if let Some(series) = series {
                sqlx::query("UPDATE post_drafts SET series_id=$2,series_order=$3 WHERE slug=$1")
                    .bind(slug)
                    .bind(series.id)
                    .bind(if series.id.is_some() { series.order } else { 0 })
                    .execute(&mut *tx)
                    .await?;
            } else if expected.is_none() && published {
                sqlx::query("UPDATE post_drafts SET (series_id,series_order)=(SELECT series_id,series_order FROM posts WHERE slug=$1) WHERE slug=$1")
                    .bind(slug).execute(&mut *tx).await?;
            }
            if expected.is_none() && !published {
                sqlx::query(
                    "INSERT INTO post_keys (id, slug, revision, created_at) VALUES ($1,$2,$1,$3)",
                )
                .bind(version)
                .bind(slug)
                .bind(super::history::timestamp(time::OffsetDateTime::now_utc())?)
                .execute(&mut *tx)
                .await?;
            }
            tx.commit().await?;
            Ok(Some(version))
        })
    }

    pub async fn discard_draft(&self, slug: &str, expected: i64) -> Result<bool> {
        with_pool!(self, |pool| {
            let mut tx = pool.begin().await?;
            sqlx::query(NEXT_VERSION).execute(&mut *tx).await?;
            let result = sqlx::query(
                "DELETE FROM post_drafts WHERE slug = $1 AND version = $2
                AND NOT EXISTS (SELECT 1 FROM posts WHERE slug = $1 AND withdrawn)",
            )
            .bind(slug)
            .bind(expected)
            .execute(&mut *tx)
            .await?;
            if result.rows_affected() != 1 {
                return Ok(false);
            }
            sqlx::query("DELETE FROM post_keys WHERE slug=$1 AND NOT EXISTS (SELECT 1 FROM posts WHERE slug=$1)")
                .bind(slug).execute(&mut *tx).await?;
            tx.commit().await?;
            Ok(true)
        })
    }

    /// Publish the current editor contents and consume the matching draft in
    /// the same transaction as the public post, revision and term assignments.
    pub async fn publish_draft(&self, input: DraftInput<'_>, expected: i64) -> Result<bool> {
        self.publish_draft_at(input, expected, None).await
    }

    /// Use the approved UTC instant for a first publication, even after downtime.
    /// Republishing always retains the date of the original article.
    pub async fn publish_draft_at(
        &self,
        input: DraftInput<'_>,
        expected: i64,
        at: Option<&str>,
    ) -> Result<bool> {
        let series = self.draft(input.slug).await?.map(|d| SeriesPlacement {
            id: d.series_id,
            order: d.series_order,
        });
        self.publish_draft_in_series(input, expected, at, series)
            .await
    }

    pub async fn publish_draft_in_series(
        &self,
        input: DraftInput<'_>,
        expected: i64,
        at: Option<&str>,
        series: Option<SeriesPlacement>,
    ) -> Result<bool> {
        let action = if input.base_version.is_some() {
            Write::Update(Some(expected))
        } else {
            Write::FromDraft(expected, at)
        };
        self.write_post(
            action,
            input.slug,
            input.title,
            input.body,
            PostSelection {
                category: Some(input.category.unwrap_or_default()),
                tags: Some(input.tags),
                series,
            },
        )
        .await
    }
}
