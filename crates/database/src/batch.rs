//! The management index contains one row per address, never an excerpt or body.
//! A selection covers both sides of that row, including a scheduled edit.
use super::{Backend, Database, StoredDraft, Term, Write, Writer, drafts::NEXT_VERSION, terms};
use anyhow::{Result, ensure};
use serde::Serialize;
use sqlx::QueryBuilder;

#[derive(Debug, sqlx::FromRow, Serialize)]
pub struct Entry {
    pub id: i64,
    pub slug: String,
    pub revision: i64,
    pub author_id: i64,
    pub title: Option<String>,
    pub published: bool,
    pub is_pinned: bool,
    pub draft_title: Option<String>,
    pub draft_version: Option<i64>,
    pub scheduled_at: Option<String>,
}

#[derive(Debug, sqlx::FromRow, Serialize)]
pub struct Choice {
    pub id: i64,
    pub kind: String,
    #[sqlx(flatten)]
    #[serde(flatten)]
    pub term: Term,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Publish,
    Draft,
    Delete,
    Pin,
    Unpin,
    MoveCategory,
    AddTag,
    RemoveTag,
}

#[derive(Clone, Copy, Default, serde::Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Filter {
    #[default]
    All,
    Live,
    Drafts,
    Scheduled,
}

const ENTRIES: &str =
    "SELECT k.id,k.slug,k.revision,COALESCE(p.author_id,d.author_id) AS author_id,COALESCE(p.is_pinned,k.pending_pin) AS is_pinned,p.title,
    COALESCE(NOT p.withdrawn,FALSE) AS published,
    d.title AS draft_title,d.version AS draft_version,d.scheduled_at
    FROM post_keys k LEFT JOIN posts p ON k.slug=p.slug
    LEFT JOIN post_drafts d ON k.slug=d.slug ";

/// Service-validated operations. Drafts and live articles have separate terms.
pub enum Change {
    Publish(StoredDraft),
    Withdraw(String),
    Cancel,
    Trash,
    Pin(bool),
    Terms {
        category: Option<String>,
        tags: Option<Vec<String>>,
    },
}

impl Database {
    pub async fn management_posts(
        &self,
        filter: Filter,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<Entry>> {
        self.management_posts_for(None, filter, limit, offset).await
    }

    pub async fn management_posts_for(
        &self,
        author: Option<i64>,
        filter: Filter,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<Entry>> {
        ensure!(limit > 0 && offset >= 0, "invalid management window");
        let conditions = match filter {
            Filter::All => "WHERE TRUE",
            Filter::Live => "WHERE NOT p.withdrawn",
            Filter::Drafts => "WHERE d.slug IS NOT NULL",
            Filter::Scheduled => "WHERE d.scheduled_at IS NOT NULL",
        };
        let sql = format!(
            "{ENTRIES} {conditions} AND (CAST($3 AS BIGINT) IS NULL OR COALESCE(p.author_id,d.author_id)=$3) ORDER BY k.revision DESC,k.id DESC LIMIT $1 OFFSET $2"
        );
        with_pool!(self, |pool| {
            Ok(sqlx::query_as(&sql)
                .bind(limit)
                .bind(offset)
                .bind(author)
                .fetch_all(pool)
                .await?)
        })
    }

    pub async fn selected_posts(&self, ids: &[i64]) -> Result<Vec<Entry>> {
        ensure!(
            !ids.is_empty() && ids.len() <= terms::BATCH_SIZE,
            "invalid selection size"
        );
        with_pool!(self, |pool| {
            let mut query = QueryBuilder::new(ENTRIES);
            query.push("WHERE k.id IN (");
            let mut params = query.separated(",");
            for id in ids {
                params.push_bind(id);
            }
            query.push(") ORDER BY k.id");
            Ok(query.build_query_as().fetch_all(pool).await?)
        })
    }

    pub async fn management_terms(&self) -> Result<Vec<Choice>> {
        with_pool!(self, |pool| {
            Ok(sqlx::query_as("SELECT k.id,t.* FROM term_keys k JOIN terms t ON k.kind=t.kind AND k.slug=t.slug ORDER BY t.kind,t.slug").fetch_all(pool).await?)
        })
    }

    /// Commit the whole reviewed set or none. A false result means that an
    /// article, approval or draft changed after loading the selection.
    pub async fn apply_batch(&self, plan: &[(&Entry, Change)]) -> Result<bool> {
        if plan.is_empty() {
            return Ok(true);
        }
        let mut writer = self.writer().await?;
        // Take the same first lock as all other article writers, including
        // draft discard. SQLite must acquire the write lock before any reads.
        with_tx!(writer, |tx| {
            sqlx::query("UPDATE draft_clock SET version=version WHERE id=1")
                .execute(&mut *tx)
                .await?;
        });
        for (row, action) in plan {
            let current: bool = with_tx!(writer, |tx| {
                sqlx::query_scalar(
                    "SELECT EXISTS (SELECT 1 FROM post_keys k
                    LEFT JOIN post_drafts d ON d.slug=k.slug
                    WHERE k.id=$1 AND k.slug=$2 AND k.revision=$3 AND COALESCE(d.version,0)=$4)",
                )
                .bind(row.id)
                .bind(&row.slug)
                .bind(row.revision)
                .bind(row.draft_version.unwrap_or(0))
                .fetch_one(&mut *tx)
                .await?
            });
            if !current || !writer.apply(row, action).await? {
                return Ok(false);
            }
        }
        writer.commit().await?;
        Ok(true)
    }
}

impl Writer<'_> {
    async fn apply(&mut self, row: &Entry, action: &Change) -> Result<bool> {
        let slug = row.slug.as_str();
        match action {
            Change::Publish(draft) => {
                ensure!(
                    draft.slug == slug && Some(draft.version) == row.draft_version,
                    "unmatched draft"
                );
                let op = if draft.base_version.is_some() {
                    Write::Update(Some(draft.version))
                } else {
                    Write::FromDraft(draft.version, None)
                };
                self.write_post(
                    op,
                    slug,
                    draft.title.trim(),
                    &draft.body,
                    super::PostSelection {
                        category: Some(draft.category.as_deref().unwrap_or_default()),
                        tags: Some(&draft.tags),
                        series: Some(super::SeriesPlacement {
                            id: draft.series_id,
                            order: draft.series_order,
                        }),
                    },
                )
                .await
            }
            Change::Trash => Ok(self.trash_post(slug, row.draft_version).await?.is_some()),
            Change::Withdraw(hash) => self.withdraw(slug, hash, row.draft_version).await,
            Change::Cancel => self
                .schedule_draft(slug, row.draft_version.unwrap_or_default(), None)
                .await
                .map(|v| v.is_some()),
            Change::Pin(pin) => with_tx!(self, |tx| {
                let next: i64 = sqlx::query_scalar(NEXT_VERSION).fetch_one(&mut *tx).await?;
                let pending = if row.title.is_some() {
                    sqlx::query("UPDATE posts SET is_pinned=$2 WHERE slug=$1")
                        .bind(slug)
                        .bind(pin)
                        .execute(&mut *tx)
                        .await?;
                    false
                } else {
                    *pin
                };
                Ok(
                    sqlx::query("UPDATE post_keys SET revision=$2,pending_pin=$3 WHERE id=$1")
                        .bind(row.id)
                        .bind(next)
                        .bind(pending)
                        .execute(&mut *tx)
                        .await?
                        .rows_affected()
                        == 1,
                )
            }),
            Change::Terms { category, tags } => with_tx!(self, |tx| {
                let next: i64 = sqlx::query_scalar(NEXT_VERSION).fetch_one(&mut *tx).await?;
                if row.published {
                    terms::replace_terms!(
                        tx,
                        "post_terms",
                        slug,
                        category.as_deref(),
                        tags.as_deref()
                    );
                    sqlx::query("UPDATE post_keys SET revision=$2 WHERE id=$1")
                        .bind(row.id)
                        .bind(next)
                        .execute(&mut *tx)
                        .await?;
                } else {
                    terms::replace_terms!(
                        tx,
                        "draft_terms",
                        slug,
                        category.as_deref(),
                        tags.as_deref()
                    );
                }
                // A scheduled edit cannot silently undo a later taxonomy change.
                sqlx::query(
                    "UPDATE post_drafts SET version=$2,scheduled_at=NULL
                             WHERE slug=$1 AND ($3 OR scheduled_at IS NOT NULL)",
                )
                .bind(slug)
                .bind(next)
                .bind(!row.published)
                .execute(&mut *tx)
                .await?;
                Ok(true)
            }),
        }
    }
}
