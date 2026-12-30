//! Staff review spans authors and includes withdrawn posts. Only comments
//! attached to a live post can be read or changed here.
use super::{Backend, CommentPage, Database, User, adjacent, history, offset, valid_content};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, Row};
use std::collections::BTreeMap;
use time::OffsetDateTime;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "TEXT", rename_all = "lowercase")]
pub enum Status {
    Pending,
    Approved,
    Rejected,
    Spam,
}

impl Status {
    pub const ALL: [Self; 4] = [Self::Pending, Self::Approved, Self::Rejected, Self::Spam];

    pub fn key(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
            Self::Spam => "spam",
        }
    }
}

#[derive(Debug, FromRow)]
pub struct Entry {
    pub id: i64,
    pub parent_id: Option<i64>,
    pub parent_name: Option<String>,
    pub reply_total: i64,
    pub likes_count: i64,
    pub status: Status,
    pub is_pinned: bool,
    pub version: i64,
    pub content: String,
    pub created_at: String,
    pub updated_at: Option<String>,
    pub reported_at: Option<String>,
    pub author_name: String,
    pub author_website: Option<String>,
    pub user_id: Option<i64>,
    pub username: Option<String>,
    pub enabled: Option<bool>,
    pub staff: Option<bool>,
    pub post_id: i64,
    pub title: String,
    pub slug: String,
    pub visible: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Patch {
    pub status: Option<Status>,
    pub active: Option<bool>,
    pub is_pinned: Option<bool>,
    pub content: Option<String>,
    #[serde(default, deserialize_with = "version")]
    pub version: Option<i64>,
}

// Legacy clients omit the revision. An explicit null must not silently
// downgrade a conditional write to an unconditional one.
fn version<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    i64::deserialize(d).map(Some)
}

impl Patch {
    fn valid(&self) -> bool {
        (self.status.is_some()
            || self.active.is_some()
            || self.content.is_some()
            || self.is_pinned.is_some())
            && self.version.is_none_or(|v| v > 0)
            && self.content.as_deref().is_none_or(valid_content)
    }

    // An explicit status wins. Deactivating an already hidden comment
    // preserves the distinction between pending, rejected and spam.
    fn next(&self, current: Status) -> Status {
        self.status.unwrap_or(match self.active {
            Some(true) => Status::Approved,
            Some(false) if current == Status::Approved => Status::Rejected,
            _ => current,
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    Denied,
    Missing,
    Stale,
    Invalid,
}

pub(super) const STAFF: &str = "SELECT id FROM users WHERE id=$1 AND session_version=$2
    AND role IN ('admin','super_admin') AND is_active AND NOT is_banned";

const FIELDS: &str = "c.id,c.status,c.version,c.likes_count,c.is_pinned,c.content,c.created_at,c.updated_at,c.reported_at,
    c.parent_id,(SELECT author_name FROM comments WHERE id=c.parent_id AND post_id=c.post_id) AS parent_name,
    (SELECT COUNT(*) FROM comments WHERE parent_id=c.id AND post_id=c.post_id) AS reply_total,
    c.author_name,c.author_website,c.user_id,u.username,(u.is_active AND NOT u.is_banned) AS enabled,
    u.role IN ('admin','super_admin') AS staff,c.post_id,b.slug,b.title";

impl Database {
    /// Count and select IDs before joining the page to its post and author.
    /// A missing staff row is distinct from an empty review queue.
    pub async fn admin_comments(
        &self,
        actor: &User,
        status: Option<Status>,
        keyword: &str,
        page: i64,
        size: i64,
    ) -> Result<Option<CommentPage<Entry>>> {
        self.filtered_comments(actor, status, keyword, false, page, size)
            .await
    }

    pub async fn filtered_comments(
        &self,
        actor: &User,
        status: Option<Status>,
        keyword: &str,
        reported_only: bool,
        page: i64,
        size: i64,
    ) -> Result<Option<CommentPage<Entry>>> {
        let start = offset(page, size)?;
        let mut predicate = String::from("post_id IS NOT NULL");
        if reported_only {
            predicate.push_str(" AND reported_at IS NOT NULL");
        }
        let mut args = Vec::new();
        if let Some(filter) = status {
            args.push(filter.key().to_owned());
            predicate.push_str(" AND status=$3");
        }
        if !keyword.is_empty() {
            let escaped = keyword
                .replace('!', "!!")
                .replace('%', "!%")
                .replace('_', "!_");
            args.push(format!("%{escaped}%"));
            let k = args.len() + 2;
            predicate.push_str(&format!(" AND (lower(content) LIKE lower(${k}) ESCAPE '!' OR lower(author_name) LIKE lower(${k}) ESCAPE '!')"));
        }
        let limit = args.len() + 3;
        let skip = limit + 1;
        let sql = format!(
            "WITH reviewer AS ({STAFF}), selected AS (
                SELECT id FROM comments WHERE {predicate}
                ORDER BY created_at DESC,id DESC LIMIT ${limit} OFFSET ${skip}
             )
             SELECT (SELECT COUNT(*) FROM comments WHERE {predicate}) AS n,
                    {FIELDS},({}) AS visible
             FROM reviewer CROSS JOIN {}
             LEFT JOIN selected s ON TRUE LEFT JOIN comments c ON c.id=s.id
             LEFT JOIN posts b ON b.id=c.post_id LEFT JOIN users u ON u.id=c.user_id
             ORDER BY c.created_at DESC,c.id DESC",
            adjacent::VISIBLE,
            self.article_clock()
        );
        with_pool!(self, |pool| {
            let mut query = sqlx::query(&sql).bind(actor.id).bind(actor.session_version);
            for arg in &args {
                query = query.bind(arg);
            }
            let rows = query.bind(size).bind(start).fetch_all(pool).await?;
            let Some(first) = rows.first() else {
                return Ok(None);
            };
            let total = first.try_get("n")?;
            let mut items = Vec::with_capacity(rows.len());
            for row in rows {
                if row.try_get::<Option<i64>, _>("id")?.is_some() {
                    items.push(Entry::from_row(&row)?);
                }
            }
            Ok(Some(CommentPage::new(items, total, page, size)))
        })
    }

    pub async fn moderate_comment(
        &self,
        actor: &User,
        id: i64,
        patch: Patch,
    ) -> Result<Result<Entry, Refusal>> {
        if !patch.valid() {
            return Ok(Err(Refusal::Invalid));
        }
        let Some(mut writer) = self.review_writer(actor).await? else {
            return Ok(Err(Refusal::Denied));
        };
        let lock = match self.0 {
            Backend::Sqlite(_) => "",
            Backend::Postgres(_) => "FOR UPDATE OF c",
        };
        let sql = format!(
            "SELECT {FIELDS},({}) AS visible
            FROM comments c JOIN posts b ON b.id=c.post_id
            CROSS JOIN {} LEFT JOIN users u ON u.id=c.user_id WHERE c.id=$1 {lock}",
            adjacent::VISIBLE,
            self.article_clock()
        );
        let saved = with_tx!(writer, |tx| {
            let Some(mut row) = sqlx::query_as::<_, Entry>(&sql)
                .bind(id)
                .fetch_optional(&mut *tx)
                .await?
            else {
                return Ok(Err(Refusal::Missing));
            };
            if patch.version.is_some_and(|v| v != row.version) {
                return Ok(Err(Refusal::Stale));
            }
            let status = patch.next(row.status);
            let pinned = patch.is_pinned.unwrap_or(row.is_pinned);
            let text = patch.content.as_deref().map(str::trim);
            if status != row.status
                || pinned != row.is_pinned
                || text.is_some_and(|t| t != row.content)
            {
                row.status = status;
                row.is_pinned = pinned;
                if let Some(t) = text {
                    row.content = t.to_owned();
                }
                row.updated_at = Some(history::timestamp(OffsetDateTime::now_utc())?);
                row.version = sqlx::query_scalar(
                    "UPDATE comments SET status=$1,is_pinned=$2,
                    content=$3,updated_at=$4,version=version+1 WHERE id=$5 RETURNING version",
                )
                .bind(status.key())
                .bind(pinned)
                .bind(&row.content)
                .bind(&row.updated_at)
                .bind(id)
                .fetch_one(&mut *tx)
                .await?;
            }
            row
        });
        writer.commit().await?;
        Ok(Ok(saved))
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Approve,
    Reject,
    Spam,
    Delete,
}

impl Action {
    fn status(self) -> Option<Status> {
        match self {
            Self::Approve => Some(Status::Approved),
            Self::Reject => Some(Status::Rejected),
            Self::Spam => Some(Status::Spam),
            Self::Delete => None,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Outcome {
    pub processed: usize,
    pub changed: u64,
    pub trash_ids: Vec<i64>,
}

impl Database {
    pub(super) async fn review_writer(&self, actor: &User) -> Result<Option<crate::Writer<'_>>> {
        let mut writer = self.interaction_writer().await?;
        let staff = match self.0 {
            Backend::Sqlite(_) => STAFF.to_owned(),
            Backend::Postgres(_) => format!("{STAFF} FOR SHARE"),
        };
        let authorized = with_tx!(writer, |tx| {
            sqlx::query(&staff)
                .bind(actor.id)
                .bind(actor.session_version)
                .fetch_optional(&mut *tx)
                .await?
                .is_some()
        });
        Ok(authorized.then_some(writer))
    }

    /// Without versions, count each existing comment once, including no-ops.
    /// With versions, the entire selection must still match the review page.
    pub async fn decide_comments(
        &self,
        actor: &User,
        action: Action,
        ids: &[i64],
        versions: Option<&[i64]>,
    ) -> Result<Result<Outcome, Refusal>> {
        if !(1..=100).contains(&ids.len()) || versions.is_some_and(|v| v.len() != ids.len()) {
            return Ok(Err(Refusal::Invalid));
        }
        let mut selected = BTreeMap::new();
        for (index, &id) in ids.iter().enumerate() {
            let expected = versions.map(|v| v[index]);
            if id <= 0
                || expected.is_some_and(|v| v <= 0)
                || selected
                    .insert(id, expected)
                    .is_some_and(|old| old != expected)
            {
                return Ok(Err(Refusal::Invalid));
            }
        }
        let Some(mut writer) = self.review_writer(actor).await? else {
            return Ok(Err(Refusal::Denied));
        };
        let lock = match self.0 {
            Backend::Sqlite(_) => "",
            Backend::Postgres(_) => "FOR UPDATE",
        };
        let base = if action == Action::Delete {
            writer.reserve_comment_ids(selected.len()).await?
        } else {
            0
        };
        let rows = with_tx!(writer, |tx| {
            let keys = placeholders(selected.len());
            let sql = format!(
                "SELECT id,version FROM comments WHERE post_id IS NOT NULL
                AND id IN ({keys}) ORDER BY id {lock}"
            );
            let mut query = sqlx::query_as::<_, (i64, i64)>(&sql);
            for id in selected.keys() {
                query = query.bind(*id);
            }
            query.fetch_all(&mut *tx).await?
        });
        if versions.is_some()
            && (rows.len() != selected.len() || rows.iter().any(|(id, v)| selected[id] != Some(*v)))
        {
            return Ok(Err(Refusal::Stale));
        }
        let n = rows.len();
        if n == 0 {
            return Ok(Ok(Outcome {
                processed: 0,
                changed: 0,
                trash_ids: Vec::new(),
            }));
        }
        let mut trash_ids = Vec::new();
        let changed = if let Some(status) = action.status() {
            with_tx!(writer, |tx| {
                let keys = placeholders(n);
                let a = n + 1;
                let b = n + 2;
                let sql = format!(
                    "UPDATE comments SET status=${a},version=version+1,updated_at=${b}
                    WHERE id IN ({keys}) AND status<>${a}"
                );
                let mut query = sqlx::query(&sql);
                for &(id, _) in &rows {
                    query = query.bind(id);
                }
                query
                    .bind(status.key())
                    .bind(history::timestamp(OffsetDateTime::now_utc())?)
                    .execute(&mut *tx)
                    .await?
                    .rows_affected()
            })
        } else {
            writer.recycle_comments(actor.id, base, &rows).await?;
            trash_ids.extend(base + 1..=base + n as i64);
            n as u64
        };
        writer.commit().await?;
        Ok(Ok(Outcome {
            processed: n,
            changed,
            trash_ids,
        }))
    }

    /// No staff override. Check the owner before comparing any supplied version.
    /// Withdrawing an article does not take away the author's control of their text.
    pub async fn delete_own_comment(
        &self,
        actor: &User,
        id: i64,
        version: Option<i64>,
    ) -> Result<Result<(), Refusal>> {
        if version.is_some_and(|v| v <= 0) {
            return Ok(Err(Refusal::Invalid));
        }
        let mut writer = self.interaction_writer().await?;
        let base = writer.reserve_comment_ids(1).await?;
        let lock = match self.0 {
            Backend::Sqlite(_) => "",
            Backend::Postgres(_) => "FOR UPDATE OF c FOR SHARE OF u",
        };
        let sql = format!(
            "SELECT c.id,c.version FROM comments c JOIN users u ON u.id=c.user_id
             WHERE c.id=$1 AND c.user_id=$2 AND c.post_id IS NOT NULL
               AND u.session_version=$3 AND u.is_active AND NOT u.is_banned {lock}"
        );
        let row = with_tx!(writer, |tx| {
            sqlx::query_as::<_, (i64, i64)>(&sql)
                .bind(id)
                .bind(actor.id)
                .bind(actor.session_version)
                .fetch_optional(tx)
                .await?
        });
        let Some(row) = row else {
            return Ok(Err(Refusal::Missing));
        };
        if version.is_some_and(|v| v != row.1) {
            return Ok(Err(Refusal::Stale));
        }
        writer.recycle_comments(actor.id, base, &[row]).await?;
        writer.commit().await?;
        Ok(Ok(()))
    }
}

impl crate::Writer<'_> {
    // Article recycling also takes this clock before any comment row locks.
    async fn reserve_comment_ids(&mut self, count: usize) -> Result<i64> {
        with_tx!(self, |tx| {
            Ok(sqlx::query_scalar(
                "UPDATE draft_clock SET version=version+$1 WHERE id=1 RETURNING version-$1",
            )
            .bind(count as i64)
            .fetch_one(tx)
            .await?)
        })
    }

    // Only IDs from the caller's locked, authorized rows may reach this step.
    // A concurrent restore must not be picked up at PostgreSQL READ COMMITTED.
    async fn recycle_comments(
        &mut self,
        actor_id: i64,
        base: i64,
        rows: &[(i64, i64)],
    ) -> Result<()> {
        let n = rows.len();
        let keys = placeholders(n);
        let a = n + 1;
        let b = n + 2;
        let sql = format!(
            "INSERT INTO comment_trash(id,comment_id,deleted_by_id,deleted_at,expires_at,
                post_id,slug,user_id,author_name,content,status,created_at,version,is_pinned,updated_at,parent_id,likes_count,reported_at,
                 guest_network,author_website,author_email,qq,github,avatar_source)
             SELECT CAST(${a} AS BIGINT)+ROW_NUMBER() OVER(ORDER BY c.id),c.id,${b},{},{},
                c.post_id,p.slug,c.user_id,c.author_name,c.content,c.status,c.created_at,
                c.version+1,c.is_pinned,c.updated_at,c.parent_id,c.likes_count,c.reported_at,
                 c.guest_network,c.author_website,c.author_email,c.qq,c.github,c.avatar_source FROM comments c JOIN posts p ON p.id=c.post_id
             WHERE c.id IN ({keys})",
            self.db.utc_now(),
            self.db.trash_expiry()
        );
        with_tx!(self, |tx| {
            let mut query = sqlx::query(&sql);
            for &(id, _) in rows {
                query = query.bind(id);
            }
            let saved = query
                .bind(base)
                .bind(actor_id)
                .execute(&mut *tx)
                .await?
                .rows_affected();
            ensure!(saved == n as u64, "incomplete comment snapshot");
            // Move the whole batch while both foreign-key destinations exist.
            for table in ["comment_reactions", "comment_reports", "notifications"] {
                let archive = format!(
                    "UPDATE {table} SET archived_comment_id=comment_id,comment_id=NULL
                 WHERE comment_id IN ({keys})"
                );
                let mut query = sqlx::query(&archive);
                for &(id, _) in rows {
                    query = query.bind(id);
                }
                query.execute(&mut *tx).await?;
            }
            // Invalidate any outstanding author and review forms for promoted
            // replies. Snapshot the whole batch before changing relationships.
            let promote = format!(
                "UPDATE comments SET parent_id=NULL,version=version+1
                 WHERE parent_id IN ({keys}) AND id NOT IN ({keys})"
            );
            let mut query = sqlx::query(&promote);
            for &(id, _) in rows {
                query = query.bind(id);
            }
            query.execute(&mut *tx).await?;
            let sql = format!("DELETE FROM comments WHERE id IN ({keys})");
            let mut query = sqlx::query(&sql);
            for &(id, _) in rows {
                query = query.bind(id);
            }
            ensure!(
                query.execute(&mut *tx).await?.rows_affected() == saved,
                "incomplete comment removal"
            );
            Ok(())
        })
    }
}

fn placeholders(count: usize) -> String {
    (1..=count)
        .map(|i| format!("${i}"))
        .collect::<Vec<_>>()
        .join(",")
}
