//! Public chronology. The HTML cache probe and both navigation APIs use the
//! same anchor and indexed seeks, without loading a neighbor's body or author.

use super::{Backend, Database};
use anyhow::Result;
use serde::Serialize;
use sqlx::FromRow;

#[derive(Debug, PartialEq, Eq, Hash, Serialize)]
pub struct PostLink {
    pub slug: String,
    pub title: String,
}

#[derive(Debug, Default, PartialEq, Eq, Hash, Serialize)]
pub struct AdjacentPosts {
    pub previous: Option<PostLink>,
    pub next: Option<PostLink>,
}

#[derive(FromRow)]
pub(super) struct LinkRow {
    prev_slug: Option<String>,
    prev_title: Option<String>,
    next_slug: Option<String>,
    next_title: Option<String>,
}

impl From<LinkRow> for AdjacentPosts {
    fn from(row: LinkRow) -> Self {
        let link = |(slug, title)| PostLink { slug, title };
        Self {
            previous: row.prev_slug.zip(row.prev_title).map(link),
            next: row.next_slug.zip(row.next_title).map(link),
        }
    }
}

pub(super) const FIELDS: &str = "older.slug AS prev_slug, older.title AS prev_title,
                                newer.slug AS next_slug, newer.title AS next_title";

// The anchor is already due, so every older row is due too. The strict tuple
// comparison and ORDER BY must use the same two columns in both directions.
pub(super) const JOINS: &str = "
    LEFT JOIN posts older ON older.id = (
        SELECT n.id FROM posts n WHERE NOT n.withdrawn
        AND (n.published_at, n.id) < (b.published_at, b.id)
        ORDER BY n.published_at DESC, n.id DESC LIMIT 1)
    LEFT JOIN posts newer ON newer.id = (
        SELECT n.id FROM posts n WHERE NOT n.withdrawn AND n.published_at <= clock.cutoff
        AND (n.published_at, n.id) > (b.published_at, b.id)
        ORDER BY n.published_at, n.id LIMIT 1)";

pub(super) const VISIBLE: &str = "NOT b.withdrawn AND b.published_at <= clock.cutoff";

// Legacy clients pass the detail response's id (a slug in Rust). Never
// interpret a reserved address as another post's row number or management id.
pub(super) fn anchor(slug: &str, legacy: bool) -> (&'static str, Option<i64>) {
    if legacy
        && slug.bytes().all(|b| b.is_ascii_digit())
        && let Ok(id) = slug.parse::<i64>()
    {
        (
            "b.id = COALESCE((SELECT id FROM posts WHERE slug=$1),
            CASE WHEN NOT EXISTS (SELECT 1 FROM post_drafts WHERE slug=$1)
                 THEN CAST($2 AS BIGINT) END)",
            Some(id),
        )
    } else {
        ("b.slug=$1", None)
    }
}

impl Database {
    // SQLite stores UTC text. PostgreSQL compares native instants, independent
    // of session zone and without freezing time at the start of a transaction.
    pub(super) fn article_source(&self) -> String {
        format!("FROM posts b CROSS JOIN {}", self.article_clock())
    }

    pub(super) fn article_clock(&self) -> &'static str {
        match self.0 {
            Backend::Sqlite(_) => "(SELECT strftime('%Y-%m-%d %H:%M:%f','now') AS cutoff) clock",
            Backend::Postgres(_) => "(SELECT statement_timestamp() AS cutoff) clock",
        }
    }

    /// Resolve an exact public slug. Only the legacy route also accepts a
    /// published row number when the number is not itself an article address.
    pub async fn adjacent_posts(&self, slug: &str, legacy: bool) -> Result<Option<AdjacentPosts>> {
        let (anchor, id) = anchor(slug, legacy);
        let sql = format!(
            "SELECT {FIELDS} {} {JOINS} WHERE {anchor} AND {VISIBLE}",
            self.article_source()
        );
        with_pool!(self, |pool| {
            let mut query = sqlx::query_as::<_, LinkRow>(&sql).bind(slug);
            if let Some(id) = id {
                query = query.bind(id);
            }
            Ok(query.fetch_optional(pool).await?.map(Into::into))
        })
    }
}
