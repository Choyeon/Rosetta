//! Flat messages have a moderation lifecycle independent of article comments.
use super::{Backend, Database, Review, User, history};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, net::IpAddr};
use time::{Duration, OffsetDateTime};

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Entry {
    pub id: i64,
    pub user_id: Option<i64>,
    pub author_name: String,
    pub author_website: Option<String>,
    pub avatar_source: String,
    pub content: String,
    pub status: String,
    pub is_pinned: bool,
    pub is_featured: bool,
    pub likes_count: i64,
    pub created_at: String,
}

// Use the same explicit projection after writes. Email is searchable by staff only.
const FIELDS: &str = "id,user_id,author_name,author_website,avatar_source,content,status,
                      is_pinned,is_featured,likes_count,created_at";

pub struct Submission<'a> {
    pub user: Option<&'a User>,
    pub name: &'a str,
    pub email: Option<&'a str>,
    pub website: Option<&'a str>,
    pub source: &'a str,
    pub peer: IpAddr,
    pub content: &'a str,
    pub review: Review,
}

fn network(peer: IpAddr) -> String {
    match peer.to_canonical() {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            format!("{a}.{b}.x.x")
        }
        IpAddr::V6(ip) => {
            let [a, b, c, d, ..] = ip.segments();
            format!("{a:x}:{b:x}:{c:x}:{d:x}::")
        }
    }
}

#[derive(Default)]
pub struct Filter<'a> {
    pub status: Option<&'a str>,
    pub include_trashed: bool,
    pub keyword: Option<&'a str>,
}

#[derive(Clone, Copy, Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Approve,
    Reject,
    Spam,
    Pin,
    Feature,
    Trash,
    Restore,
    Delete,
}

impl Action {
    fn update(self, single: bool) -> (&'static str, &'static str) {
        match self {
            Self::Approve => ("approve", "status='approved'"),
            Self::Reject => ("reject", "status='rejected'"),
            Self::Spam => ("spam", "status='spam'"),
            Self::Pin if single => ("toggle_pin", "is_pinned=NOT is_pinned"),
            Self::Feature if single => ("toggle_feature", "is_featured=NOT is_featured"),
            Self::Pin => ("pin", "is_pinned=TRUE"),
            Self::Feature => ("feature", "is_featured=TRUE"),
            Self::Trash => ("trash", "deleted_at=$2"),
            Self::Restore => ("restore", "deleted_at=NULL"),
            Self::Delete => ("delete", ""),
        }
    }
}

pub struct Moderated {
    pub processed: usize,
    pub entry: Option<Entry>,
}

impl Database {
    pub async fn guestbook(
        &self,
        viewer: Option<&User>,
        filter: Filter<'_>,
        limit: i64,
        offset: i64,
    ) -> Result<(Vec<Entry>, i64)> {
        ensure!(
            (1..=100).contains(&limit) && offset >= 0,
            "invalid guestbook window"
        );
        let viewer = viewer.filter(|u| u.enabled());
        let staff = viewer.is_some_and(|u| u.role.staff());
        let search = filter
            .keyword
            .filter(|v| staff && !v.is_empty())
            .map(|v| format!("%{}%", v.to_lowercase()));
        let status = if staff {
            filter.status.unwrap_or("all")
        } else {
            "approved"
        };
        let scope = match (staff, filter.include_trashed, status) {
            (true, true, _) => "TRUE",
            (true, false, "trashed") => "deleted_at IS NOT NULL",
            _ => "deleted_at IS NULL",
        };
        let unrestricted = staff && (filter.include_trashed || matches!(status, "all" | "trashed"));
        let predicate = format!("FROM guestbook_entries WHERE {scope}
            AND ($1 OR status=$2 OR (user_id=$3 AND status IN ('pending','rejected')))
            AND (CAST($4 AS TEXT) IS NULL OR lower(content) LIKE $4 OR lower(author_name) LIKE $4 OR lower(author_email) LIKE $4)");
        let count = format!("SELECT COUNT(*) {predicate}");
        let list = format!(
            "SELECT {FIELDS} {predicate} ORDER BY is_pinned DESC,is_featured DESC,created_at DESC,id DESC LIMIT $5 OFFSET $6"
        );
        let own = viewer.filter(|_| !staff).map(|u| u.id);
        let begin = match self.0 {
            Backend::Sqlite(_) => "BEGIN",
            Backend::Postgres(_) => "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY",
        };
        with_pool!(self, |pool| {
            let mut tx = pool.begin_with(begin).await?;
            let total = sqlx::query_scalar(&count)
                .bind(unrestricted)
                .bind(status)
                .bind(own)
                .bind(&search)
                .fetch_one(&mut *tx)
                .await?;
            let rows = sqlx::query_as(&list)
                .bind(unrestricted)
                .bind(status)
                .bind(own)
                .bind(&search)
                .bind(limit)
                .bind(offset)
                .fetch_all(&mut *tx)
                .await?;
            tx.commit().await?;
            Ok((rows, total))
        })
    }

    /// A missing row means the masked network posted within the last 30 seconds.
    pub async fn post_guestbook(&self, data: Submission<'_>) -> Result<Option<Entry>> {
        let mask = network(data.peer);
        let mut writer = self.interaction_writer().await?;
        // BEGIN IMMEDIATE serializes SQLite. Take the per-network lock before
        // the visibility check so independent PostgreSQL connections agree.
        if let super::writer::Connection::Pg(tx) = writer.connection() {
            sqlx::query("SELECT pg_advisory_xact_lock(hashtext('guestbook'), hashtext($1))")
                .bind(&mask)
                .execute(tx)
                .await?;
        }
        let now = OffsetDateTime::now_utc();
        let status = match data.review {
            Review::Automatic => "approved",
            Review::Required => "pending",
            Review::Rejected => "rejected",
        };
        let sql = format!("INSERT INTO guestbook_entries
            (user_id,author_name,author_email,author_website,avatar_source,network,content,status,created_at)
            SELECT $1,$2,$3,$4,$5,$6,$7,$8,$9 WHERE NOT EXISTS
            (SELECT 1 FROM guestbook_entries WHERE network=$6 AND created_at >= $10)
            RETURNING {FIELDS}");
        let entry = with_tx!(writer, |tx| {
            sqlx::query_as(&sql)
                .bind(data.user.map(|u| u.id))
                .bind(data.name)
                .bind(data.email)
                .bind(data.website)
                .bind(data.source)
                .bind(&mask)
                .bind(data.content)
                .bind(status)
                .bind(history::timestamp(now)?)
                .bind(history::timestamp(now - Duration::seconds(30))?)
                .fetch_optional(tx)
                .await?
        });
        writer.commit().await?;
        Ok(entry)
    }

    pub async fn like_guestbook(&self, id: i64) -> Result<Option<i64>> {
        with_pool!(self, |pool| {
            Ok(sqlx::query_scalar(
                "UPDATE guestbook_entries SET likes_count=likes_count+1
                WHERE id=$1 AND deleted_at IS NULL AND status='approved' RETURNING likes_count",
            )
            .bind(id)
            .fetch_optional(pool)
            .await?)
        })
    }

    pub async fn moderate_guestbook(
        &self,
        actor: &User,
        ids: &[i64],
        action: Action,
        single: bool,
    ) -> Result<Moderated> {
        ensure!(
            (1..=500).contains(&ids.len()) && (!single || ids.len() == 1),
            "invalid guestbook selection"
        );
        let mut writer = self.interaction_writer().await?;
        let (event, set) = action.update(single);
        let sql = if action == Action::Delete {
            "DELETE FROM guestbook_entries WHERE id=$1".to_owned()
        } else {
            format!("UPDATE guestbook_entries SET {set} WHERE id=$1")
        };
        let now = history::timestamp(OffsetDateTime::now_utc())?;
        let lock = match self.0 {
            Backend::Sqlite(_) => "",
            Backend::Postgres(_) => " FOR SHARE",
        };
        let staff = format!(
            "SELECT id FROM users WHERE id=$1 AND session_version=$2
            AND role IN ('admin','super_admin') AND is_active AND NOT is_banned{lock}"
        );
        let mut processed = 0;
        let entry = with_tx!(writer, |tx| {
            ensure!(
                sqlx::query_scalar::<_, i64>(&staff)
                    .bind(actor.id)
                    .bind(actor.session_version)
                    .fetch_optional(&mut *tx)
                    .await?
                    .is_some(),
                "guestbook staff access revoked"
            );
            // Stable lock order and one audit row per distinct existing ID.
            for id in ids.iter().copied().collect::<BTreeSet<_>>() {
                let mut query = sqlx::query(&sql).bind(id);
                if action == Action::Trash {
                    query = query.bind(&now);
                }
                if query.execute(&mut *tx).await?.rows_affected() == 0 {
                    continue;
                }
                sqlx::query("INSERT INTO guestbook_audit(actor_id,entry_id,action,created_at) VALUES($1,$2,$3,$4)")
                    .bind(actor.id).bind(id).bind(event).bind(&now).execute(&mut *tx).await?;
                processed += 1;
            }
            if single && processed == 1 && action != Action::Delete {
                Some(
                    sqlx::query_as(&format!(
                        "SELECT {FIELDS} FROM guestbook_entries WHERE id=$1"
                    ))
                    .bind(ids[0])
                    .fetch_one(tx)
                    .await?,
                )
            } else {
                None
            }
        });
        writer.commit().await?;
        Ok(Moderated { processed, entry })
    }
}
