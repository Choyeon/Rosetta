//! A schedule belongs to the draft version, never to a reusable public URL.
//! UTC instants have a fixed fractional width so lexical and chronological
//! ordering agree, including when the database session uses a different zone.

use super::{Backend, Database, drafts::NEXT_VERSION};
use anyhow::{Result, ensure};
use serde::Serialize;

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct ScheduledDraft {
    pub slug: String,
    pub title: String,
    pub version: i64,
    pub scheduled_at: String,
}

impl Database {
    /// Assign or revoke a schedule. Both operations issue a fresh edit token
    /// but leave the draft text, selection and last content save time intact.
    pub async fn schedule_draft(
        &self,
        slug: &str,
        expected: i64,
        at: Option<&str>,
    ) -> Result<Option<i64>> {
        let mut writer = self.writer().await?;
        let next = writer.schedule_draft(slug, expected, at).await?;
        if next.is_some() {
            writer.commit().await?;
        }
        Ok(next)
    }

    pub async fn scheduled(&self, limit: i64, offset: i64) -> Result<Vec<ScheduledDraft>> {
        self.scheduled_for(None, limit, offset).await
    }

    pub async fn scheduled_for(
        &self,
        author: Option<i64>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<ScheduledDraft>> {
        ensure!(limit > 0 && offset >= 0, "invalid schedule window");
        with_pool!(self, |pool| {
            Ok(sqlx::query_as(
                "SELECT slug, title, version, scheduled_at FROM post_drafts
                 WHERE scheduled_at IS NOT NULL AND (CAST($3 AS BIGINT) IS NULL OR author_id=$3) ORDER BY scheduled_at, slug LIMIT $1 OFFSET $2",
            )
            .bind(limit)
            .bind(offset).bind(author)
            .fetch_all(pool)
            .await?)
        })
    }

    /// Keyset pagination keeps the scan moving even if an individual job
    /// fails and stays queued. Successful jobs disappear as they are committed.
    pub async fn due_drafts(
        &self,
        now: &str,
        after: Option<&ScheduledDraft>,
    ) -> Result<Vec<ScheduledDraft>> {
        let (at, slug) = after.map_or(("", ""), |row| {
            (row.scheduled_at.as_str(), row.slug.as_str())
        });
        with_pool!(self, |pool| {
            Ok(sqlx::query_as(
                "SELECT slug, title, version, scheduled_at FROM post_drafts
                 WHERE scheduled_at <= $1 AND (scheduled_at, slug) > ($2, $3)
                 ORDER BY scheduled_at, slug LIMIT 50",
            )
            .bind(now)
            .bind(at)
            .bind(slug)
            .fetch_all(pool)
            .await?)
        })
    }
}
impl super::Writer<'_> {
    pub(super) async fn schedule_draft(
        &mut self,
        slug: &str,
        expected: i64,
        at: Option<&str>,
    ) -> Result<Option<i64>> {
        with_tx!(self, |tx| {
            let version: i64 = sqlx::query_scalar(NEXT_VERSION).fetch_one(&mut *tx).await?;
            let result = sqlx::query(
                "UPDATE post_drafts SET version = $3, scheduled_at = $4
                 WHERE slug = $1 AND version = $2 AND (CAST($4 AS TEXT) IS NOT NULL OR scheduled_at IS NOT NULL)",
            ).bind(slug).bind(expected).bind(version).bind(at).execute(&mut *tx).await?;
            if result.rows_affected() == 0 {
                return Ok(None);
            }
            Ok(Some(version))
        })
    }
}
