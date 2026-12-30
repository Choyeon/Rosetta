//! Content lifecycle transitions. A trash entry owns its copies of both
//! article versions and all history, independently of any future slug reuse.

use std::fmt;

use crate::moderation::Status;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "TEXT", rename_all = "lowercase")]
pub enum TrashKind {
    Post,
    Comment,
}

#[derive(Debug, Serialize)]
pub struct Restored {
    pub slug: String,
    pub resource_type: TrashKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment_id: Option<i64>,
}

/// Only the exact parent article, never a new user of its slug, can receive a comment.
#[derive(Debug)]
pub struct OriginalPostMissing;

impl fmt::Display for OriginalPostMissing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("original article is unavailable")
    }
}
impl std::error::Error for OriginalPostMissing {}

use super::{Backend, Database, drafts::NEXT_VERSION};

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct TrashEntry {
    pub id: i64,
    pub slug: String,
    pub title: String,
    pub deleted_at: String,
    pub expires_at: String,
    pub published: bool,
    pub has_draft: bool,
    pub resource_type: TrashKind,
    pub can_restore: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<Status>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_pinned: Option<bool>,
}

/// The original address was claimed by another article or a new draft.
#[derive(Debug)]
pub struct SlugOccupied;

impl fmt::Display for SlugOccupied {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the original post slug is already in use")
    }
}

impl std::error::Error for SlugOccupied {}

const COPY_TERMS: &str = "
    INSERT INTO trash_terms (trash_id, draft, kind, term_slug)
    SELECT $2, FALSE, kind, term_slug FROM post_terms WHERE post_slug = $1
    UNION ALL
    SELECT $2, TRUE, kind, term_slug FROM draft_terms WHERE post_slug = $1";

const RESTORE_DRAFT: &str = "
    INSERT INTO post_drafts (slug, author_id, post_slug, base_version, version, title, body, saved_at, series_id, series_order)
    SELECT slug, draft_author_id, CASE WHEN author_id IS NOT NULL THEN slug END, base_version,
           $2, draft_title, draft_body, draft_saved_at, draft_series_id, draft_series_order
    FROM post_trash WHERE id = $1 AND draft_author_id IS NOT NULL";

impl Database {
    pub(crate) fn trash_expiry(&self) -> &'static str {
        match self.0 {
            Backend::Sqlite(_) => "datetime('now', '+30 days')",
            Backend::Postgres(_) => {
                "to_char((statement_timestamp() AT TIME ZONE 'UTC') + interval '30 days', 'YYYY-MM-DD HH24:MI:SS')"
            }
        }
    }

    pub(crate) fn utc_now(&self) -> &'static str {
        match self.0 {
            Backend::Sqlite(_) => "CURRENT_TIMESTAMP",
            Backend::Postgres(_) => {
                "to_char(statement_timestamp() AT TIME ZONE 'UTC', 'YYYY-MM-DD HH24:MI:SS')"
            }
        }
    }

    fn for_update(&self) -> &'static str {
        match self.0 {
            Backend::Sqlite(_) => "",
            Backend::Postgres(_) => " FOR UPDATE",
        }
    }

    /// Hide the live article while preserving edits. Supply the current content
    /// hash to seed a new draft, or the exact version of the existing draft.
    pub async fn withdraw(
        &self,
        slug: &str,
        base_version: &str,
        expected_draft: Option<i64>,
    ) -> Result<bool> {
        let mut writer = self.writer().await?;
        let result = writer.withdraw(slug, base_version, expected_draft).await?;
        if result {
            writer.commit().await?;
        }
        Ok(result)
    }

    /// Atomically remove the article and/or draft. An absent expected version
    /// means that the caller saw no draft. On mismatch nothing is moved.
    pub async fn trash_post(&self, slug: &str, expected_draft: Option<i64>) -> Result<Option<i64>> {
        let mut writer = self.writer().await?;
        let result = writer.trash_post(slug, expected_draft).await?;
        if result.is_some() {
            writer.commit().await?;
        }
        Ok(result)
    }

    /// Only unexpired entries are visible, even between maintenance runs.
    pub async fn trash(&self, limit: i64, offset: i64) -> Result<Vec<TrashEntry>> {
        self.trash_for(None, limit, offset).await
    }

    pub async fn trash_for(
        &self,
        author: Option<i64>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<TrashEntry>> {
        self.trash_items(author, None, limit, offset).await
    }

    // Article scope is author-specific. Comment moderation is site-wide.
    fn trash_selection(&self) -> String {
        format!(
            "SELECT id FROM post_trash WHERE expires_at > {now} AND $2
                  AND (CAST($1 AS BIGINT) IS NULL OR COALESCE(author_id,draft_author_id)=$1)
                 UNION ALL SELECT id FROM comment_trash WHERE expires_at > {now} AND $3",
            now = self.utc_now()
        )
    }

    pub async fn trash_items(
        &self,
        author: Option<i64>,
        filter: Option<TrashKind>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<TrashEntry>> {
        ensure!(limit > 0 && offset >= 0, "invalid trash window");
        let sql=format!("WITH selected AS ({} ORDER BY id DESC LIMIT $4 OFFSET $5)
            SELECT s.id,COALESCE(p.slug,c.slug) AS slug,
                COALESCE(p.deleted_at,c.deleted_at) AS deleted_at,
                COALESCE(p.expires_at,c.expires_at) AS expires_at,
                COALESCE(p.published,FALSE) AS published,p.draft_author_id IS NOT NULL AS has_draft,
                CASE WHEN p.id IS NULL THEN substr(c.content,1,120) WHEN p.published THEN p.title
                     ELSE COALESCE(NULLIF(p.draft_title,''),p.title,'') END AS title,
                CASE WHEN p.id IS NULL THEN 'comment' ELSE 'post' END AS resource_type,
                (p.id IS NOT NULL OR c.post_id IS NOT NULL) AS can_restore,
                c.comment_id,c.author_name,c.status,c.is_pinned
            FROM selected s LEFT JOIN post_trash p ON p.id=s.id LEFT JOIN comment_trash c ON c.id=s.id
            ORDER BY s.id DESC", self.trash_selection());
        with_pool!(self, |pool| {
            Ok(sqlx::query_as(&sql)
                .bind(author)
                .bind(filter != Some(TrashKind::Comment))
                .bind(filter != Some(TrashKind::Post))
                .bind(limit)
                .bind(offset)
                .fetch_all(pool)
                .await?)
        })
    }

    pub async fn trash_count(&self) -> Result<i64> {
        self.trash_count_for(None).await
    }

    pub async fn trash_count_for(&self, author: Option<i64>) -> Result<i64> {
        self.trash_total(author, None).await
    }

    pub async fn trash_total(&self, author: Option<i64>, filter: Option<TrashKind>) -> Result<i64> {
        let sql = format!(
            "SELECT COUNT(*) FROM ({}) AS selected",
            self.trash_selection()
        );
        with_pool!(self, |pool| {
            Ok(sqlx::query_scalar(&sql)
                .bind(author)
                .bind(filter != Some(TrashKind::Comment))
                .bind(filter != Some(TrashKind::Post))
                .fetch_one(pool)
                .await?)
        })
    }

    /// Restore the original visibility and consume the entry exactly once.
    /// On a slug collision the full snapshot remains intact for a later retry.
    pub async fn restore_trash(&self, id: i64) -> Result<Option<String>> {
        self.restore_trash_for(None, id).await
    }

    pub async fn restore_trash_for(&self, author: Option<i64>, id: i64) -> Result<Option<String>> {
        Ok(self
            .restore_entry_for(author, id)
            .await?
            .map(|entry| entry.slug))
    }

    pub async fn restore_entry_for(
        &self,
        author: Option<i64>,
        id: i64,
    ) -> Result<Option<Restored>> {
        let comment = format!(
            "SELECT comment_id,slug,post_id FROM comment_trash
            WHERE id=$1 AND expires_at > {}{}",
            self.utc_now(),
            self.for_update()
        );
        let select = format!(
            "SELECT slug FROM post_trash WHERE id = $1 AND (CAST($2 AS BIGINT) IS NULL OR COALESCE(author_id,draft_author_id)=$2) AND expires_at > {}{}",
            self.utc_now(),
            self.for_update()
        );
        let (published, saved, identity) = match self.0 {
            Backend::Sqlite(_) => ("published_at", "saved_at", ""),
            Backend::Postgres(_) => (
                "published_at::timestamp AT TIME ZONE 'UTC'",
                "saved_at::timestamp AT TIME ZONE 'UTC'",
                "OVERRIDING SYSTEM VALUE",
            ),
        };
        let post = format!(
            "INSERT INTO posts (author_id, slug, title, body, excerpt, word_count, published_at, withdrawn, generation, is_pinned, views, allow_comments, series_id, series_order)
             SELECT author_id, slug, title, body, excerpt, word_count, {published}, NOT published, $2, is_pinned, views, allow_comments, series_id, series_order
             FROM post_trash WHERE id = $1 AND author_id IS NOT NULL"
        );
        let revisions = format!(
            "INSERT INTO post_revisions (id, post_slug, revision_number, title, body, word_count, saved_at)
             {identity} SELECT id, $2, revision_number, title, body, word_count, {saved}
             FROM trash_revisions WHERE trash_id = $1"
        );
        with_pool!(self, |pool| {
            let mut tx = pool.begin().await?;
            let version: i64 = sqlx::query_scalar(NEXT_VERSION).fetch_one(&mut *tx).await?;
            if let Some((comment_id, slug, post_id)) =
                sqlx::query_as::<_, (i64, String, Option<i64>)>(&comment)
                    .bind(id)
                    .fetch_optional(&mut *tx)
                    .await?
            {
                if post_id.is_none() {
                    tx.rollback().await?;
                    return Err(OriginalPostMissing.into());
                }
                sqlx::query(
                    "INSERT INTO comments(id,user_id,post_id,author_name,content,status,
                        created_at,version,is_pinned,updated_at,parent_id,likes_count,reported_at,
                    guest_network,author_website,author_email,qq,github,avatar_source)
                    SELECT t.comment_id,t.user_id,t.post_id,t.author_name,t.content,t.status,t.created_at,
                        t.version,t.is_pinned,t.updated_at,r.id,t.likes_count,t.reported_at,
                    t.guest_network,t.author_website,t.author_email,t.qq,t.github,t.avatar_source FROM comment_trash t
                    LEFT JOIN comments r ON r.id=t.parent_id AND r.post_id=t.post_id AND r.parent_id IS NULL
                    WHERE t.id=$1",
                )
                .bind(id)
                .execute(&mut *tx)
                .await?;
                for table in ["comment_reactions", "comment_reports", "notifications"] {
                    sqlx::query(&format!(
                        "UPDATE {table} SET comment_id=archived_comment_id,archived_comment_id=NULL
                     WHERE archived_comment_id=$1",
                    ))
                    .bind(comment_id)
                    .execute(&mut *tx)
                    .await?;
                }
                sqlx::query("DELETE FROM comment_trash WHERE id=$1")
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
                tx.commit().await?;
                return Ok(Some(Restored {
                    slug,
                    resource_type: TrashKind::Comment,
                    comment_id: Some(comment_id),
                }));
            }
            let slug: Option<String> = sqlx::query_scalar(&select)
                .bind(id)
                .bind(author)
                .fetch_optional(&mut *tx)
                .await?;
            let Some(slug) = slug else {
                tx.rollback().await?;
                return Ok(None);
            };
            let taken: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM posts WHERE slug = $1)
                     OR EXISTS (SELECT 1 FROM post_drafts WHERE slug = $1)",
            )
            .bind(&slug)
            .fetch_one(&mut *tx)
            .await?;
            if taken {
                tx.rollback().await?;
                return Err(SlugOccupied.into());
            }
            for statement in [&post[..], RESTORE_DRAFT] {
                sqlx::query(statement)
                    .bind(id)
                    .bind(version)
                    .execute(&mut *tx)
                    .await?;
            }
            for statement in [
                "INSERT INTO post_terms (post_slug, kind, term_slug)
                 SELECT $2, kind, term_slug FROM trash_terms WHERE trash_id = $1 AND NOT draft",
                "INSERT INTO draft_terms (post_slug, kind, term_slug)
                 SELECT $2, kind, term_slug FROM trash_terms WHERE trash_id = $1 AND draft",
                &revisions,
                "UPDATE reading_history SET post_id=(SELECT id FROM posts WHERE slug=$2), trash_id=NULL
                 WHERE trash_id=$1",
                "UPDATE post_likes SET post_id=(SELECT id FROM posts WHERE slug=$2), trash_id=NULL
                 WHERE trash_id=$1",
                "UPDATE comment_trash SET post_id=(SELECT id FROM posts WHERE slug=$2), trash_id=NULL
                 WHERE trash_id=$1",
                "UPDATE comments SET post_id=(SELECT id FROM posts WHERE slug=$2), trash_id=NULL
                 WHERE trash_id=$1",
                "UPDATE favorites SET post_id=(SELECT id FROM posts WHERE slug=$2), trash_id=NULL
                 WHERE trash_id=$1",
            ] {
                sqlx::query(statement)
                    .bind(id)
                    .bind(&slug)
                    .execute(&mut *tx)
                    .await?;
            }
            sqlx::query(
                "INSERT INTO post_keys (id, slug, revision, pending_pin, created_at)
                 SELECT $2, slug, $2, author_id IS NULL AND is_pinned, created_at FROM post_trash WHERE id=$1",
            )
            .bind(id)
            .bind(version)
            .execute(&mut *tx)
            .await?;
            sqlx::query("DELETE FROM post_trash WHERE id = $1")
                .bind(id)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            Ok(Some(Restored {
                slug,
                resource_type: TrashKind::Post,
                comment_id: None,
            }))
        })
    }

    /// A confirmation opened before expiry must see the same cutoff as restore.
    pub async fn purge_trash(&self, id: i64) -> Result<bool> {
        self.purge_trash_for(None, id).await
    }

    pub async fn purge_trash_for(&self, author: Option<i64>, id: i64) -> Result<bool> {
        Ok(self.remove_entries(author, None, id, true).await? == 1)
    }

    /// Clear the reviewed set only. Later arrivals have strictly larger IDs.
    pub async fn empty_trash(&self, through_id: i64) -> Result<u64> {
        self.empty_trash_for(None, through_id).await
    }

    pub async fn empty_trash_for(&self, author: Option<i64>, through_id: i64) -> Result<u64> {
        self.empty_selection(author, None, through_id).await
    }

    pub async fn empty_selection(
        &self,
        author: Option<i64>,
        filter: Option<TrashKind>,
        through_id: i64,
    ) -> Result<u64> {
        self.remove_entries(author, filter, through_id, false).await
    }

    async fn remove_entries(
        &self,
        author: Option<i64>,
        filter: Option<TrashKind>,
        id: i64,
        single: bool,
    ) -> Result<u64> {
        let op = if single { "=" } else { "<=" };
        let comments = format!(
            "DELETE FROM comment_trash WHERE id {op} $1 AND expires_at > {}",
            self.utc_now()
        );
        let posts = format!(
            "DELETE FROM post_trash WHERE id {op} $1 AND expires_at > {}
            AND (CAST($2 AS BIGINT) IS NULL OR COALESCE(author_id,draft_author_id)=$2)",
            self.utc_now()
        );
        with_pool!(self, |pool| {
            let mut tx = pool.begin().await?;
            let mut removed = 0;
            if filter != Some(TrashKind::Post) {
                removed += sqlx::query(&comments)
                    .bind(id)
                    .execute(&mut *tx)
                    .await?
                    .rows_affected();
            }
            if filter != Some(TrashKind::Comment) {
                removed += sqlx::query(&posts)
                    .bind(id)
                    .bind(author)
                    .execute(&mut *tx)
                    .await?
                    .rows_affected();
            }
            ensure!(!single || removed <= 1, "duplicate trash identity");
            tx.commit().await?;
            Ok(removed)
        })
    }

    /// Prune independent comments first. Purging an article only detaches
    /// any still-retained snapshots, never publishes or deletes them.
    pub async fn prune_trash(&self) -> Result<u64> {
        let mut total = 0;
        for table in ["comment_trash", "post_trash"] {
            let sql = format!(
                "DELETE FROM {table} WHERE id IN
                (SELECT id FROM {table} WHERE expires_at <= {} ORDER BY expires_at LIMIT 500)",
                self.utc_now()
            );
            with_pool!(self, |pool| {
                loop {
                    let removed = sqlx::query(&sql).execute(pool).await?.rows_affected();
                    total += removed;
                    if removed < 500 {
                        break;
                    }
                }
            });
        }
        Ok(total)
    }
}

impl super::Writer<'_> {
    pub(super) async fn withdraw(
        &mut self,
        slug: &str,
        base_version: &str,
        expected_draft: Option<i64>,
    ) -> Result<bool> {
        let insert = format!(
            "INSERT INTO post_drafts
                (slug, author_id, post_slug, base_version, version, title, body, saved_at, series_id, series_order)
             SELECT slug, author_id, slug, $2, $3, title, body, {}, series_id, series_order FROM posts WHERE slug = $1
             ON CONFLICT (slug) DO NOTHING",
            self.db.utc_now()
        );
        with_tx!(self, |tx| {
            let version: i64 = sqlx::query_scalar(NEXT_VERSION).fetch_one(&mut *tx).await?;
            let changed = sqlx::query(
                "UPDATE posts SET withdrawn = TRUE, generation = $2 WHERE slug = $1 AND NOT withdrawn"
            )
            .bind(slug).bind(version).execute(&mut *tx).await?;
            if changed.rows_affected() == 0 {
                return Ok(false);
            }
            let draft = match expected_draft {
                Some(expected) => sqlx::query(
                    "UPDATE post_drafts SET scheduled_at = NULL, version = $3 WHERE post_slug = $1 AND version = $2",
                )
                .bind(slug)
                .bind(expected)
                .bind(version),
                None => sqlx::query(&insert)
                    .bind(slug)
                    .bind(base_version)
                    .bind(version),
            };
            if draft.execute(&mut *tx).await?.rows_affected() == 0 {
                return Ok(false);
            }
            if expected_draft.is_none() {
                sqlx::query(
                    "INSERT INTO draft_terms (post_slug, kind, term_slug)
                     SELECT post_slug, kind, term_slug FROM post_terms WHERE post_slug = $1",
                )
                .bind(slug)
                .execute(&mut *tx)
                .await?;
            }
            sqlx::query("UPDATE post_keys SET revision=$2 WHERE slug=$1")
                .bind(slug)
                .bind(version)
                .execute(&mut *tx)
                .await?;
            Ok(true)
        })
    }

    pub(super) async fn trash_post(
        &mut self,
        slug: &str,
        expected_draft: Option<i64>,
    ) -> Result<Option<i64>> {
        let lock_post = format!(
            "SELECT id FROM posts WHERE slug = $1{}",
            self.db.for_update()
        );
        let lock_draft = format!(
            "SELECT version FROM post_drafts WHERE slug = $1{}",
            self.db.for_update()
        );
        // PostgreSQL dates are copied at full precision. Do not round a
        // historical publication or revision to the UI's whole seconds.
        let expiry = self.db.trash_expiry();
        let (published, saved) = match self.db.0 {
            Backend::Sqlite(_) => ("p.published_at", "saved_at"),
            Backend::Postgres(_) => (
                "to_char(p.published_at AT TIME ZONE 'UTC', 'YYYY-MM-DD HH24:MI:SS.US')",
                "to_char(saved_at AT TIME ZONE 'UTC', 'YYYY-MM-DD HH24:MI:SS.US')",
            ),
        };
        let snapshot = format!(
            "INSERT INTO post_trash (id, slug, deleted_at, expires_at, published,
                 author_id, title, body, excerpt, word_count, published_at,
                 draft_author_id, draft_title, draft_body, draft_saved_at, base_version, is_pinned, views, created_at, allow_comments, series_id, series_order, draft_series_id, draft_series_order)
             SELECT $2, s.slug, {}, {expiry}, COALESCE(NOT p.withdrawn, FALSE),
                    p.author_id, p.title, p.body, p.excerpt, p.word_count, {published},
                    d.author_id, d.title, d.body, d.saved_at, d.base_version, COALESCE(p.is_pinned, k.pending_pin, FALSE), COALESCE(p.views, 0), k.created_at, COALESCE(p.allow_comments, TRUE), p.series_id, COALESCE(p.series_order, 0), d.series_id, COALESCE(d.series_order, 0)
             FROM (SELECT $1 AS slug) s LEFT JOIN posts p ON p.slug = s.slug
             LEFT JOIN post_drafts d ON d.slug = s.slug LEFT JOIN post_keys k ON k.slug=s.slug",
            self.db.utc_now()
        );
        let revisions = format!(
            "INSERT INTO trash_revisions (trash_id, id, revision_number, title, body, word_count, saved_at)
             SELECT $2, id, revision_number, title, body, word_count, {saved}
             FROM post_revisions WHERE post_slug = $1"
        );
        with_tx!(self, |tx| {
            // Lock in the same order as save and publish. The post lock covers
            // concurrent text edits, the draft lock also covers direct discards.
            let id: i64 = sqlx::query_scalar(NEXT_VERSION).fetch_one(&mut *tx).await?;
            let post = sqlx::query(&lock_post)
                .bind(slug)
                .fetch_optional(&mut *tx)
                .await?;
            let draft: Option<i64> = sqlx::query_scalar(&lock_draft)
                .bind(slug)
                .fetch_optional(&mut *tx)
                .await?;
            if draft != expected_draft || (post.is_none() && draft.is_none()) {
                return Ok(None);
            }
            for statement in [
                &snapshot[..],
                COPY_TERMS,
                &revisions,
                "UPDATE reading_history SET trash_id=$2, post_id=NULL
                 WHERE post_id=(SELECT id FROM posts WHERE slug=$1)",
                "UPDATE post_likes SET trash_id=$2, post_id=NULL
                 WHERE post_id=(SELECT id FROM posts WHERE slug=$1)",
                "UPDATE comment_trash SET trash_id=$2,post_id=NULL
                 WHERE post_id=(SELECT id FROM posts WHERE slug=$1)",
                "UPDATE comments SET trash_id=$2, post_id=NULL, version=version+1
                 WHERE post_id=(SELECT id FROM posts WHERE slug=$1)",
                "UPDATE favorites SET trash_id=$2, post_id=NULL
                 WHERE post_id=(SELECT id FROM posts WHERE slug=$1)",
            ] {
                sqlx::query(statement)
                    .bind(slug)
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
            }
            let remove = if post.is_some() {
                "DELETE FROM posts WHERE slug = $1"
            } else {
                "DELETE FROM post_drafts WHERE slug = $1"
            };
            sqlx::query(remove).bind(slug).execute(&mut *tx).await?;
            sqlx::query("DELETE FROM post_keys WHERE slug=$1")
                .bind(slug)
                .execute(&mut *tx)
                .await?;
            Ok(Some(id))
        })
    }
}
