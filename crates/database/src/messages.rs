//! Participant-scoped direct messages. Never join conversations on a timestamp.
use super::{Backend, Database, User, history, is_local_avatar, profile_images::ACTIVE_AVATAR};
use anyhow::{Result, ensure};
use serde::Serialize;
use sqlx::{FromRow, Row};
use time::OffsetDateTime;

#[derive(FromRow, Serialize)]
pub struct Peer {
    pub id: i64,
    pub username: String,
    pub nickname: Option<String>,
    pub avatar: Option<String>,
    #[sqlx(skip)]
    pub resolved_avatar_url: Option<String>,
    #[serde(skip)]
    pub available: bool,
}

impl Peer {
    fn public(mut self) -> Self {
        if !self.available {
            self.username.clear();
            self.nickname = None;
            self.avatar = None;
        }
        self.avatar = self.avatar.filter(|url| is_local_avatar(url));
        self.resolved_avatar_url.clone_from(&self.avatar);
        self
    }
}

#[derive(Serialize)]
pub struct Preview {
    pub content: String,
    pub created_at: String,
    pub is_mine: bool,
}

#[derive(Serialize)]
pub struct Conversation {
    pub user: Peer,
    pub last_message: Preview,
    pub unread_count: i64,
}

#[derive(Serialize, FromRow)]
pub struct Message {
    pub id: i64,
    pub content: String,
    pub is_mine: bool,
    pub is_read: bool,
    pub created_at: String,
}

#[derive(Serialize, FromRow)]
pub struct Sent {
    pub id: i64,
    pub content: String,
    pub recipient_id: i64,
    pub created_at: String,
}

#[derive(Serialize)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub total_pages: i64,
}

impl<T> Page<T> {
    fn new(items: Vec<T>, total: i64, page: i64, page_size: i64) -> Self {
        Self {
            items,
            total,
            page,
            page_size,
            total_pages: total / page_size + i64::from(total % page_size != 0),
        }
    }
}

#[derive(Serialize)]
pub struct Thread {
    pub other_user: Peer,
    #[serde(flatten)]
    pub messages: Page<Message>,
}

#[derive(Clone, Copy)]
pub enum Mark {
    One(i64),
    FromUser(i64),
}

pub fn valid_body(content: &str) -> bool {
    !content.trim().is_empty() && !content.contains('\0') && content.chars().count() <= 5000
}

fn offset(page: i64, size: i64) -> Result<i64> {
    ensure!(
        page > 0 && (1..=100).contains(&size),
        "invalid message window"
    );
    Ok((page - 1).saturating_mul(size))
}

const READER: &str = "EXISTS (SELECT 1 FROM users me WHERE me.id=$1 AND me.session_version=$2
    AND me.is_active AND NOT me.is_banned)";
const AVAILABLE: &str = "u.is_active AND NOT u.is_banned AND COALESCE(p.public_profile,TRUE)";
const PAIR: &str = "((sender_id=$1 AND recipient_id=$3) OR (sender_id=$3 AND recipient_id=$1))";

impl Database {
    pub async fn send_message(
        &self,
        reader: &User,
        recipient: i64,
        content: &str,
    ) -> Result<Option<Sent>> {
        ensure!(
            reader.id != recipient && valid_body(content),
            "invalid message"
        );
        let sql = format!(
            "INSERT INTO private_messages(sender_id,recipient_id,content,created_at)
            SELECT $1,u.id,$4,$5 FROM users u LEFT JOIN user_preferences p ON p.user_id=u.id
            WHERE {READER} AND u.id=$3 AND {AVAILABLE}
            RETURNING id,recipient_id,content,created_at"
        );
        with_pool!(self, |pool| {
            Ok(sqlx::query_as(&sql)
                .bind(reader.id)
                .bind(reader.session_version)
                .bind(recipient)
                .bind(content)
                .bind(history::timestamp(OffsetDateTime::now_utc())?)
                .fetch_optional(pool)
                .await?)
        })
    }

    pub async fn unread_messages(&self, reader: &User) -> Result<i64> {
        let sql = format!(
            "SELECT COUNT(*) FROM private_messages WHERE recipient_id=$1 AND NOT is_read AND {READER}"
        );
        with_pool!(self, |pool| {
            Ok(sqlx::query_scalar(&sql)
                .bind(reader.id)
                .bind(reader.session_version)
                .fetch_one(pool)
                .await?)
        })
    }

    pub async fn mark_messages(&self, reader: &User, mark: Mark) -> Result<u64> {
        let (predicate, id) = match mark {
            Mark::One(id) => ("id=$3", id),
            Mark::FromUser(id) => ("sender_id=$3 AND NOT is_read", id),
        };
        let sql = format!(
            "UPDATE private_messages SET is_read=TRUE WHERE recipient_id=$1 AND {predicate} AND {READER}"
        );
        with_pool!(self, |pool| {
            Ok(sqlx::query(&sql)
                .bind(reader.id)
                .bind(reader.session_version)
                .bind(id)
                .execute(pool)
                .await?
                .rows_affected())
        })
    }

    pub async fn conversations(
        &self,
        reader: &User,
        page: i64,
        size: i64,
    ) -> Result<Page<Conversation>> {
        let start = offset(page, size)?;
        let sql=format!("WITH mine AS (
            SELECT CASE WHEN sender_id=$1 THEN recipient_id ELSE sender_id END peer,
                   id,recipient_id,is_read FROM private_messages
            WHERE (sender_id=$1 OR recipient_id=$1) AND {READER}
        ), latest AS (
            SELECT peer,MAX(id) last_id,COUNT(CASE WHEN recipient_id=$1 AND NOT is_read THEN 1 END) unread
            FROM mine GROUP BY peer
        ), selected AS (
            SELECT l.*,m.created_at,m.sender_id=$1 AS is_mine,substr(m.content,1,101) AS preview
            FROM latest l JOIN private_messages m ON m.id=l.last_id
            ORDER BY m.created_at DESC,m.id DESC LIMIT $3 OFFSET $4
        )
        SELECT totals.total,s.*,u.id,u.username,u.nickname,a.url AS avatar,({AVAILABLE}) AS available
        FROM (SELECT COUNT(*) total FROM latest) totals
        LEFT JOIN selected s ON TRUE LEFT JOIN users u ON u.id=s.peer
        LEFT JOIN user_preferences p ON p.user_id=u.id LEFT JOIN user_avatars a ON {ACTIVE_AVATAR}
        ORDER BY s.created_at DESC,s.last_id DESC");
        with_pool!(self, |pool| {
            let rows = sqlx::query(&sql)
                .bind(reader.id)
                .bind(reader.session_version)
                .bind(size)
                .bind(start)
                .fetch_all(pool)
                .await?;
            let mut items = Vec::with_capacity(rows.len());
            let mut total = 0;
            for row in &rows {
                total = row.try_get("total")?;
                if row.try_get::<Option<i64>, _>("last_id")?.is_none() {
                    continue;
                }
                let mut content: String = row.try_get("preview")?;
                if let Some((end, _)) = content.char_indices().nth(100) {
                    content.truncate(end);
                    content.push_str("...");
                }
                items.push(Conversation {
                    user: Peer::from_row(row)?.public(),
                    last_message: Preview {
                        content,
                        created_at: row.try_get("created_at")?,
                        is_mine: row.try_get("is_mine")?,
                    },
                    unread_count: row.try_get("unread")?,
                });
            }
            let mut result = Page::new(items, total, page, size);
            result.total_pages = result.total_pages.max(1);
            Ok(result)
        })
    }

    /// Preserve history when a peer hides their profile. Don't expose an
    /// unavailable peer to anyone who has never corresponded with them.
    pub async fn conversation(
        &self,
        reader: &User,
        peer: i64,
        page: i64,
        size: i64,
        mark_read: bool,
    ) -> Result<Option<Thread>> {
        let start = offset(page, size)?;
        let profile = format!(
            "SELECT u.id,u.username,u.nickname,a.url AS avatar,({AVAILABLE}) AS available
            FROM users u LEFT JOIN user_preferences p ON p.user_id=u.id
            LEFT JOIN user_avatars a ON {ACTIVE_AVATAR} WHERE u.id=$3 AND {READER}
            AND (({AVAILABLE}) OR EXISTS(SELECT 1 FROM private_messages WHERE {PAIR}))"
        );
        // Fix the upper bound before acknowledging. A later arrival must stay unread.
        let bounds = format!(
            "SELECT COUNT(*), COALESCE(MAX(id),0) FROM private_messages WHERE {PAIR} AND {READER}"
        );
        let messages = format!(
            "SELECT id,content,sender_id=$1 AS is_mine,is_read,created_at
            FROM private_messages WHERE {PAIR} AND {READER} AND id<=$4
            ORDER BY created_at DESC,id DESC LIMIT $5 OFFSET $6"
        );
        let begin = match self.0 {
            Backend::Sqlite(_) if mark_read => "BEGIN IMMEDIATE",
            Backend::Sqlite(_) => "BEGIN",
            Backend::Postgres(_) => "BEGIN ISOLATION LEVEL REPEATABLE READ",
        };
        with_pool!(self, |pool| {
            let mut tx = pool.begin_with(begin).await?;
            let Some(other) = sqlx::query_as::<_, Peer>(&profile)
                .bind(reader.id)
                .bind(reader.session_version)
                .bind(peer)
                .fetch_optional(&mut *tx)
                .await?
            else {
                return Ok(None);
            };
            let (total, last): (i64, i64) = sqlx::query_as(&bounds)
                .bind(reader.id)
                .bind(reader.session_version)
                .bind(peer)
                .fetch_one(&mut *tx)
                .await?;
            if mark_read && total > 0 {
                sqlx::query("UPDATE private_messages SET is_read=TRUE WHERE recipient_id=$1 AND sender_id=$2 AND id<=$3 AND NOT is_read")
                    .bind(reader.id).bind(peer).bind(last).execute(&mut *tx).await?;
            }
            let mut items = sqlx::query_as::<_, Message>(&messages)
                .bind(reader.id)
                .bind(reader.session_version)
                .bind(peer)
                .bind(last)
                .bind(size)
                .bind(start)
                .fetch_all(&mut *tx)
                .await?;
            tx.commit().await?;
            items.reverse();
            Ok(Some(Thread {
                other_user: other.public(),
                messages: Page::new(items, total, page, size),
            }))
        })
    }
}
