//! Revision bodies stay in the database until a protected detail read.

use super::{Backend, Database};
use anyhow::{Result, ensure};
use serde::Serialize;

// Keep the previous text in the very same transaction as the new article and
// its assignments. Re-saving or editing only the taxonomy does not add history.
pub(super) const SNAPSHOT: &str = "
    INSERT INTO post_revisions (post_slug, revision_number, title, body, word_count)
    SELECT slug, (SELECT COALESCE(MAX(revision_number), 0) + 1
                  FROM post_revisions WHERE post_slug = $1), title, body, word_count
    FROM posts WHERE slug = $1 AND (title <> $2 OR body <> $3)";

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct RevisionSummary {
    pub id: i64,
    pub revision_number: i64,
    pub title: String,
    pub word_count: i64,
    pub saved_at: String,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Revision {
    #[serde(flatten)]
    #[sqlx(flatten)]
    pub summary: RevisionSummary,
    pub body: String,
}

impl Database {
    fn saved_at(&self) -> &'static str {
        match self.0 {
            Backend::Sqlite(_) => "saved_at",
            Backend::Postgres(_) => {
                "to_char(saved_at AT TIME ZONE 'UTC', 'YYYY-MM-DD HH24:MI:SS') AS saved_at"
            }
        }
    }

    pub async fn post_title(&self, slug: &str) -> Result<Option<String>> {
        with_pool!(self, |pool| {
            Ok(
                sqlx::query_scalar("SELECT title FROM posts WHERE slug = $1 AND NOT withdrawn")
                    .bind(slug)
                    .fetch_optional(pool)
                    .await?,
            )
        })
    }

    pub async fn revisions(
        &self,
        slug: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<RevisionSummary>> {
        ensure!(limit > 0 && offset >= 0, "invalid revision window");
        let sql = format!(
            "SELECT id, revision_number, title, word_count, {} FROM post_revisions
             WHERE post_slug = $1 AND EXISTS (SELECT 1 FROM posts WHERE slug = $1 AND NOT withdrawn)
             ORDER BY revision_number DESC LIMIT $2 OFFSET $3",
            self.saved_at()
        );
        with_pool!(self, |pool| {
            Ok(sqlx::query_as(&sql)
                .bind(slug)
                .bind(limit)
                .bind(offset)
                .fetch_all(pool)
                .await?)
        })
    }

    pub async fn revision_number(&self, slug: &str, id: i64) -> Result<Option<i64>> {
        with_pool!(self, |pool| {
            Ok(sqlx::query_scalar(
                "SELECT revision_number FROM post_revisions WHERE post_slug = $1 AND id = $2
                 AND EXISTS (SELECT 1 FROM posts WHERE slug = $1 AND NOT withdrawn)",
            )
            .bind(slug)
            .bind(id)
            .fetch_optional(pool)
            .await?)
        })
    }

    pub async fn revision(&self, slug: &str, id: i64) -> Result<Option<Revision>> {
        let sql = format!(
            "SELECT id, revision_number, title, word_count, {}, body FROM post_revisions
             WHERE post_slug = $1 AND id = $2
             AND EXISTS (SELECT 1 FROM posts WHERE slug = $1 AND NOT withdrawn)",
            self.saved_at()
        );
        with_pool!(self, |pool| {
            Ok(sqlx::query_as(&sql)
                .bind(slug)
                .bind(id)
                .fetch_optional(pool)
                .await?)
        })
    }
}
