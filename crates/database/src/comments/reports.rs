//! Report history is private. Only a pending flag belongs on the review queue.
use super::{
    Backend, CommentPage, Database, User, adjacent, history, moderation, offset, reactions::Surface,
};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, Row};
use std::net::IpAddr;
use time::{Duration, OffsetDateTime};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "TEXT", rename_all = "lowercase")]
pub enum Reason {
    Spam,
    Abuse,
    Offtopic,
    Other,
}

impl Reason {
    pub fn key(self) -> &'static str {
        match self {
            Self::Spam => "spam",
            Self::Abuse => "abuse",
            Self::Offtopic => "offtopic",
            Self::Other => "other",
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub reason: Reason,
    pub detail: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Handled,
    Dismissed,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "TEXT", rename_all = "lowercase")]
pub enum Status {
    #[default]
    Open,
    Handled,
    Dismissed,
}

impl Status {
    pub fn key(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Handled => "handled",
            Self::Dismissed => "dismissed",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    Invalid,
    Missing,
    Own,
    Denied,
}

#[derive(Debug, Serialize)]
pub struct Receipt {
    pub id: i64,
    pub comment_id: i64,
    pub status: Status,
    pub duplicate: bool,
}

#[derive(Debug, Serialize, FromRow)]
pub struct Item {
    pub id: i64,
    pub comment_id: i64,
    pub post_id: i64,
    pub reason: Reason,
    pub detail: Option<String>,
    pub status: Status,
    pub reporter_user_id: Option<i64>,
    pub reporter_name: Option<String>,
    pub reporter_ip: String,
    pub comment_excerpt: String,
    pub comment_author: String,
    pub comment_status: moderation::Status,
    pub post_slug: String,
    pub post_title: String,
    pub created_at: String,
    pub handled_at: Option<String>,
    pub handled_by: Option<String>,
}

impl Item {
    fn excerpt(mut self) -> Self {
        let content = self.comment_excerpt.trim().replace('\r', "");
        let mut chars = content.chars();
        self.comment_excerpt = chars.by_ref().take(120).collect();
        if chars.next().is_some() {
            self.comment_excerpt.push('…');
        }
        self
    }
}

#[derive(Debug, Serialize)]
pub struct Updated {
    #[serde(flatten)]
    pub item: Item,
    pub comment_reported: bool,
}

#[derive(Debug, Serialize, FromRow)]
pub struct Counts {
    pub open: i64,
    pub handled: i64,
    pub dismissed: i64,
    pub total: i64,
}

impl Counts {
    pub fn count(&self, status: Option<Status>) -> i64 {
        match status {
            None => self.total,
            Some(Status::Open) => self.open,
            Some(Status::Handled) => self.handled,
            Some(Status::Dismissed) => self.dismissed,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Queue {
    #[serde(flatten)]
    pub list: CommentPage<Item>,
    pub counts: Counts,
}

const FIELDS: &str = "r.id,r.comment_id,c.post_id,r.reason,r.detail,r.status,r.reporter_user_id,
    COALESCE(NULLIF(u.nickname,''),u.username) AS reporter_name,r.reporter_ip,
    c.content AS comment_excerpt,c.author_name AS comment_author,c.status AS comment_status,
    b.slug AS post_slug,b.title AS post_title,r.created_at,r.handled_at,
    COALESCE(NULLIF(h.nickname,''),h.username) AS handled_by";
const JOINS: &str = "LEFT JOIN comments c ON c.id=r.comment_id
    LEFT JOIN posts b ON b.id=c.post_id
    LEFT JOIN users u ON u.id=r.reporter_user_id
    LEFT JOIN users h ON h.id=r.handled_by_id";

impl Database {
    /// A per-comment lock covers both the rolling anonymous window and the
    /// last-open transition. Acquire it before looking up an existing report.
    pub async fn report_comment(
        &self,
        id: i64,
        reader: Option<&User>,
        peer: IpAddr,
        input: Input,
        surface: Surface<'_>,
    ) -> Result<Result<Receipt, Refusal>> {
        let raw = input.detail.as_deref().unwrap_or_default();
        if raw.chars().count() > 500 || raw.contains('\0') {
            return Ok(Err(Refusal::Invalid));
        }
        let detail = raw.trim();
        let ip = peer.to_canonical().to_string();
        let uid = reader.map(|u| u.id);
        let (slug, generation) = match surface {
            Surface::Api => (None, None),
            Surface::Discussion { slug, generation } => (Some(slug), Some(generation)),
        };
        let lock = match self.0 {
            Backend::Sqlite(_) => "",
            Backend::Postgres(_) => "FOR SHARE OF b FOR UPDATE OF c",
        };
        let sql=format!("SELECT c.user_id AS author {} AND (CAST($2 AS BIGINT) IS NULL OR v.id IS NOT NULL)
            AND (CAST($4 AS TEXT) IS NULL OR (b.slug=$4 AND b.generation=$5 AND c.status='approved' AND {})) {lock}",
            self.readable_comment_source(),adjacent::VISIBLE);
        let mut writer = self.interaction_writer().await?;
        let receipt = with_tx!(writer, |tx| {
            let Some(target) = sqlx::query(&sql)
                .bind(id)
                .bind(uid)
                .bind(reader.map(|v| v.session_version))
                .bind(slug)
                .bind(generation)
                .fetch_optional(&mut *tx)
                .await?
            else {
                return Ok(Err(Refusal::Missing));
            };
            if uid.is_some() && uid == target.try_get::<Option<i64>, _>("author")? {
                return Ok(Err(Refusal::Own));
            }
            let now = OffsetDateTime::now_utc();
            let existing=sqlx::query_scalar::<_,i64>(
                "SELECT id FROM comment_reports WHERE comment_id=$1 AND status='open'
                 AND (reporter_user_id=$2 OR (CAST($2 AS BIGINT) IS NULL AND reporter_user_id IS NULL
                      AND reporter_ip=$3 AND created_at>=$4)) ORDER BY id DESC LIMIT 1")
                .bind(id).bind(uid).bind(&ip).bind(history::timestamp(now-Duration::hours(24))?)
                .fetch_optional(&mut *tx).await?;
            let report_id = if let Some(key) = existing {
                key
            } else {
                let stamp = history::timestamp(now)?;
                let key=sqlx::query_scalar("INSERT INTO comment_reports(comment_id,reporter_user_id,reporter_ip,reason,detail,created_at)
                    VALUES($1,$2,$3,$4,$5,$6) RETURNING id")
                    .bind(id).bind(uid).bind(&ip).bind(input.reason.key()).bind((!detail.is_empty()).then_some(detail))
                    .bind(&stamp).fetch_one(&mut *tx).await?;
                sqlx::query(
                    "UPDATE comments SET reported_at=$1 WHERE id=$2 AND reported_at IS NULL",
                )
                .bind(&stamp)
                .bind(id)
                .execute(&mut *tx)
                .await?;
                key
            };
            Receipt {
                id: report_id,
                comment_id: id,
                status: Status::Open,
                duplicate: existing.is_some(),
            }
        });
        writer.commit().await?;
        Ok(Ok(receipt))
    }

    /// Resolve against the original comment's current post, never a reused slug.
    /// Counts and the requested page share one statement snapshot, even on an empty page.
    pub async fn comment_reports(
        &self,
        actor: &User,
        status: Option<Status>,
        page: i64,
        size: i64,
    ) -> Result<Option<Queue>> {
        let skip = offset(page, size)?;
        let sql = format!(
            "WITH reviewer AS ({}), active AS (
                SELECT r.id,r.status,r.created_at FROM comment_reports r
                JOIN comments c ON c.id=r.comment_id WHERE c.post_id IS NOT NULL
             ), totals AS (
                SELECT COUNT(*) AS total,COUNT(CASE WHEN status='open' THEN 1 END) AS open,
                COUNT(CASE WHEN status='handled' THEN 1 END) AS handled,
                COUNT(CASE WHEN status='dismissed' THEN 1 END) AS dismissed FROM active
             ), selected AS (
                SELECT id FROM active WHERE CAST($3 AS TEXT) IS NULL OR status=$3
                ORDER BY created_at DESC,id DESC LIMIT $4 OFFSET $5
             )
             SELECT totals.*, {FIELDS} FROM reviewer CROSS JOIN totals
             LEFT JOIN selected s ON TRUE LEFT JOIN comment_reports r ON r.id=s.id
             {JOINS} ORDER BY r.created_at DESC,r.id DESC",
            moderation::STAFF
        );
        with_pool!(self, |pool| {
            let rows = sqlx::query(&sql)
                .bind(actor.id)
                .bind(actor.session_version)
                .bind(status.map(Status::key))
                .bind(size)
                .bind(skip)
                .fetch_all(pool)
                .await?;
            let Some(first) = rows.first() else {
                return Ok(None);
            };
            let counts = Counts::from_row(first)?;
            let mut items = Vec::with_capacity(rows.len());
            for row in rows {
                if row.try_get::<Option<i64>, _>("id")?.is_some() {
                    items.push(Item::from_row(&row)?.excerpt());
                }
            }
            Ok(Some(Queue {
                list: CommentPage::new(items, counts.count(status), page, size),
                counts,
            }))
        })
    }

    pub async fn resolve_report(
        &self,
        actor: &User,
        id: i64,
        decision: Decision,
    ) -> Result<Result<Updated, Refusal>> {
        let Some(mut writer) = self.review_writer(actor).await? else {
            return Ok(Err(Refusal::Denied));
        };
        let lock = match self.0 {
            Backend::Sqlite(_) => "",
            Backend::Postgres(_) => "FOR UPDATE OF c",
        };
        let target = format!(
            "SELECT c.id FROM comments c JOIN comment_reports r ON r.comment_id=c.id
            WHERE r.id=$1 AND c.post_id IS NOT NULL {lock}"
        );
        let result = with_tx!(writer, |tx| {
            let Some(comment_id) = sqlx::query_scalar::<_, i64>(&target)
                .bind(id)
                .fetch_optional(&mut *tx)
                .await?
            else {
                return Ok(Err(Refusal::Missing));
            };
            let status = match decision {
                Decision::Handled => Status::Handled,
                Decision::Dismissed => Status::Dismissed,
            };
            sqlx::query("UPDATE comment_reports SET status=$1,handled_at=$2,handled_by_id=$3 WHERE id=$4 AND comment_id=$5")
                .bind(status.key()).bind(history::timestamp(OffsetDateTime::now_utc())?).bind(actor.id).bind(id).bind(comment_id)
                .execute(&mut *tx).await?;
            let comment_reported:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM comment_reports WHERE comment_id=$1 AND status='open')")
                .bind(comment_id).fetch_one(&mut *tx).await?;
            if !comment_reported {
                sqlx::query("UPDATE comments SET reported_at=NULL WHERE id=$1")
                    .bind(comment_id)
                    .execute(&mut *tx)
                    .await?;
            }
            let sql = format!("SELECT {FIELDS} FROM comment_reports r {JOINS} WHERE r.id=$1");
            let item = sqlx::query_as::<_, Item>(&sql)
                .bind(id)
                .fetch_one(&mut *tx)
                .await?
                .excerpt();
            Updated {
                item,
                comment_reported,
            }
        });
        writer.commit().await?;
        Ok(Ok(result))
    }
}
