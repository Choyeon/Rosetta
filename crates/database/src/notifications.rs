//! Route once at submission. Approval, privacy changes, recycling and edits
//! take effect on the next read without copying private text into the inbox.
use super::{
    Backend, Database, User, Writer, adjacent, comments, is_local_avatar,
    profile_images::ACTIVE_AVATAR,
};
use anyhow::{Result, ensure};
use serde::Serialize;
use sqlx::{FromRow, Row};
use std::collections::BTreeMap;

#[derive(Debug, Serialize)]
pub struct Actor {
    pub id: i64,
    pub username: String,
    pub nickname: Option<String>,
    pub avatar: Option<String>,
    pub resolved_avatar_url: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Notification {
    pub id: i64,
    pub level: String,
    pub title: String,
    pub message: String,
    pub verb: String,
    pub link: Option<String>,
    pub is_read: bool,
    pub actor: Option<Actor>,
    pub created_at: String,
}

#[derive(Debug, Serialize)]
pub struct Inbox {
    pub items: Vec<Notification>,
    pub total: i64,
    pub unread_count: i64,
    #[serde(skip)]
    pub read_count: i64,
    pub page: i64,
    pub page_size: i64,
    pub total_pages: i64,
}

#[derive(Debug, Default, Serialize)]
pub struct Stats {
    pub total: i64,
    pub unread: i64,
    pub read: i64,
    pub type_distribution: BTreeMap<String, i64>,
}

#[derive(Debug, Clone, Copy)]
pub enum Action {
    Read(i64),
    Delete(i64),
    ReadAll,
    Clear { read_only: bool },
}

impl Writer<'_> {
    pub(crate) async fn route_notifications(&mut self, id: i64) -> Result<()> {
        // A single join against account ids also deduplicates a post author
        // who owns the parent. In that case the more specific reply wins.
        with_tx!(self, |tx| {
            sqlx::query(
                "INSERT INTO notifications(recipient_id,comment_id,verb)
                 SELECT r.id,c.id,CASE WHEN r.id=p.user_id THEN 'comment_reply_received'
                              ELSE 'post_comment_received' END
                 FROM comments c JOIN posts b ON b.id=c.post_id
                 LEFT JOIN comments p ON p.id=c.parent_id
                 JOIN users r ON (r.id=b.author_id OR r.id=p.user_id)
                 WHERE c.id=$1 AND (c.user_id IS NULL OR r.id<>c.user_id)",
            )
            .bind(id)
            .execute(tx)
            .await?;
        });
        Ok(())
    }
}

#[derive(FromRow)]
struct Entry {
    id: i64,
    comment_id: i64,
    verb: String,
    is_read: bool,
    slug: String,
    title: String,
    content: String,
    created_at: String,
    author_name: String,
    actor_id: Option<i64>,
    username: Option<String>,
    nickname: Option<String>,
    avatar: Option<String>,
}

impl From<Entry> for Notification {
    fn from(row: Entry) -> Self {
        let actor = row.actor_id.zip(row.username).map(|(id, username)| Actor {
            id,
            username,
            nickname: row.nickname,
            avatar: None,
            resolved_avatar_url: row.avatar.filter(|url| is_local_avatar(url)),
        });
        let mut excerpt = row.content.chars();
        let mut preview: String = excerpt.by_ref().take(80).collect();
        if excerpt.next().is_some() {
            preview.push('…');
        }
        let name = row.author_name;
        let message = if row.verb == "comment_reply_received" {
            format!("{name} 回复了你的评论：{preview}")
        } else {
            format!("你的文章《{}》收到 {name} 的新评论：{preview}", row.title)
        };
        Self {
            id: row.id,
            level: "info".into(),
            title: "评论通知".into(),
            message,
            verb: row.verb,
            link: Some(format!(
                "/comments/{}/all#comment-{}",
                row.slug, row.comment_id
            )),
            is_read: row.is_read,
            actor,
            created_at: row.created_at,
        }
    }
}

impl Database {
    // A hidden item cannot be counted, acknowledged or deleted by probing its
    // number. Bulk writes use the same audience as the unfiltered list.
    fn inbox_source(&self) -> String {
        format!("FROM notifications n JOIN users r ON r.id=n.recipient_id
                 JOIN comments c ON c.id=n.comment_id JOIN posts b ON b.id=c.post_id
                 CROSS JOIN {} WHERE r.id=$1 AND r.session_version=$2 AND r.is_active AND NOT r.is_banned
                 AND {} AND {}",self.article_clock(),adjacent::VISIBLE,comments::PUBLIC)
    }

    pub async fn notifications(
        &self,
        reader: &User,
        page: i64,
        page_size: i64,
        unread_only: bool,
    ) -> Result<Inbox> {
        ensure!(
            page > 0 && (1..=100).contains(&page_size),
            "invalid inbox window"
        );
        let sql=format!(
            "WITH inbox AS (SELECT n.id,n.comment_id,n.verb,n.is_read,c.created_at {}), totals AS (
                SELECT COUNT(*) AS n,COUNT(CASE WHEN NOT is_read THEN 1 END) AS unread FROM inbox
             ), selected AS (
                SELECT * FROM inbox WHERE NOT $3 OR NOT is_read
                ORDER BY created_at DESC,id DESC LIMIT $4 OFFSET $5
             )
             SELECT totals.*,s.*,b.slug,substr(b.title,1,80) AS title,substr(c.content,1,81) AS content,
                    CASE WHEN c.guest_network IS NOT NULL OR u.id IS NOT NULL THEN c.author_name ELSE '匿名用户' END AS author_name,
                    u.id AS actor_id,u.username,u.nickname,a.url AS avatar
             FROM totals LEFT JOIN selected s ON TRUE
             LEFT JOIN comments c ON c.id=s.comment_id LEFT JOIN posts b ON b.id=c.post_id
             LEFT JOIN user_preferences p ON p.user_id=c.user_id
             LEFT JOIN users u ON u.id=c.user_id AND u.is_active AND NOT u.is_banned
                AND COALESCE(p.public_profile,TRUE) AND COALESCE(p.show_comments,TRUE)
             LEFT JOIN user_avatars a ON {ACTIVE_AVATAR}
             ORDER BY s.created_at DESC,s.id DESC",self.inbox_source());
        with_pool!(self, |pool| {
            let rows = sqlx::query(&sql)
                .bind(reader.id)
                .bind(reader.session_version)
                .bind(unread_only)
                .bind(page_size)
                .bind((page - 1).saturating_mul(page_size))
                .fetch_all(pool)
                .await?;
            let totals = rows.first().ok_or(sqlx::Error::RowNotFound)?;
            let all: i64 = totals.try_get("n")?;
            let unread_count: i64 = totals.try_get("unread")?;
            let total = if unread_only { unread_count } else { all };
            let mut items = Vec::with_capacity(rows.len());
            for row in &rows {
                if row.try_get::<Option<i64>, _>("id")?.is_some() {
                    items.push(Entry::from_row(row)?.into());
                }
            }
            Ok(Inbox {
                items,
                total,
                unread_count,
                read_count: all - unread_count,
                page,
                page_size,
                total_pages: total / page_size + i64::from(total % page_size != 0),
            })
        })
    }

    pub async fn notification_stats(&self, reader: &User) -> Result<Stats> {
        let sql=format!(
            "WITH inbox AS (SELECT n.verb,n.is_read {}) SELECT verb,COUNT(*),COUNT(CASE WHEN NOT is_read THEN 1 END)
             FROM inbox GROUP BY verb",self.inbox_source());
        with_pool!(self, |pool| {
            let mut stats = Stats::default();
            let rows = sqlx::query_as::<_, (String, i64, i64)>(&sql)
                .bind(reader.id)
                .bind(reader.session_version)
                .fetch_all(pool)
                .await?;
            for (verb, n, unread) in rows {
                stats.total += n;
                stats.unread += unread;
                stats.type_distribution.insert(verb, n);
            }
            stats.read = stats.total - stats.unread;
            Ok(stats)
        })
    }

    /// Missing and foreign ids both return None. Re-reading an owned row succeeds.
    pub async fn change_notifications(&self, reader: &User, action: Action) -> Result<Option<u64>> {
        let command = match action {
            Action::Read(_) | Action::ReadAll => "UPDATE notifications SET is_read=TRUE",
            Action::Delete(_) | Action::Clear { .. } => "DELETE FROM notifications",
        };
        let (filter, id) = match action {
            Action::Read(id) | Action::Delete(id) => (" AND id=$3", Some(id)),
            Action::ReadAll => (" AND NOT is_read", None),
            Action::Clear { read_only: true } => (" AND is_read", None),
            Action::Clear { read_only: false } => ("", None),
        };
        let sql = format!(
            "{command} WHERE recipient_id=$1{filter} AND id IN (SELECT n.id {})",
            self.inbox_source()
        );
        with_pool!(self, |pool| {
            let mut query = sqlx::query(&sql)
                .bind(reader.id)
                .bind(reader.session_version);
            if let Some(id) = id {
                query = query.bind(id);
            }
            let changed = query.execute(pool).await?.rows_affected();
            Ok((id.is_none() || changed != 0).then_some(changed))
        })
    }
}
