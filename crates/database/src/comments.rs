//! Comments and one level of replies follow the publication through recycling.
use super::{Backend, Database, ReadingTarget, User, adjacent, history, my_posts::OWNED};
use anyhow::{Result, ensure};
use serde::Serialize;
use sqlx::{FromRow, Row};

#[derive(Debug, Clone, Copy)]
pub enum Review {
    Automatic,
    Required,
    Rejected,
}

#[derive(Debug, FromRow, Serialize)]
pub struct Comment {
    pub id: i64,
    pub post_id: i64,
    pub parent_id: Option<i64>,
    #[sqlx(skip)]
    pub replies: Vec<Comment>,
    #[sqlx(skip)]
    pub reply_total: i64,
    pub likes_count: i64,
    pub author_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author_website: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_guest: bool,
    /// Only the author's private HTML needs a version for its confirmation form.
    #[serde(skip)]
    pub own_version: Option<i64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_pinned: bool,
    pub content: String,
    pub status: String,
    pub created_at: String,
}

#[derive(Debug)]
pub enum CommentWrite {
    Created(Box<Comment>),
    Invalid,
    Missing,
    Closed,
    ParentMissing,
    WrongPost,
    TooDeep,
    TooFrequent,
}

#[derive(Debug, FromRow, Serialize)]
pub struct MyComment {
    pub id: i64,
    pub likes_count: i64,
    pub content: String,
    pub post_id: i64,
    pub post_title: Option<String>,
    pub post_slug: Option<String>,
    pub active: bool,
    #[serde(skip)]
    pub version: i64,
    #[serde(skip)]
    pub status: String,
    pub created_at: String,
}

#[derive(Debug, Serialize)]
pub struct CommentPage<T> {
    pub items: Vec<T>,
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub total_pages: i64,
}

impl<T> CommentPage<T> {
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

#[derive(Debug, FromRow, Serialize, PartialEq, Eq)]
pub struct AccountStats {
    pub posts: i64,
    pub comments: i64,
    pub likes: i64,
}

fn offset(page: i64, size: i64) -> Result<i64> {
    ensure!(
        page > 0 && (1..=100).contains(&size),
        "invalid comments window"
    );
    Ok((page - 1).saturating_mul(size))
}

/// The public audience requires both levels to be approved on the same post.
pub(crate) const PUBLIC: &str = "c.status='approved' AND (c.parent_id IS NULL OR EXISTS (
    SELECT 1 FROM comments root WHERE root.id=c.parent_id AND root.post_id=c.post_id AND root.status='approved'))";

pub(crate) fn public_count() -> String {
    format!("(SELECT COUNT(*) FROM comments c WHERE c.post_id=b.id AND {PUBLIC})")
}

mod archive;
mod guests;
pub mod moderation;
pub mod reactions;
pub mod reports;
mod threads;
pub use archive::{Contribution, ContributionPost};
pub use guests::{CommentWriter, Guest};

fn valid_content(content: &str) -> bool {
    content.chars().count() <= 3000
        && content.trim().chars().count() >= 2
        && content
            .chars()
            .all(|c| !c.is_control() || matches!(c, '\t' | '\r' | '\n'))
}

impl Database {
    /// The client cannot select an author, moderation state or timestamp.
    pub async fn create_comment(
        &self,
        reader: &User,
        target: ReadingTarget<'_>,
        content: &str,
        review: Review,
    ) -> Result<CommentWrite> {
        self.submit_comment(reader, target, None, content, review)
            .await
    }

    pub async fn submit_comment(
        &self,
        reader: &User,
        target: ReadingTarget<'_>,
        parent_id: Option<i64>,
        content: &str,
        review: Review,
    ) -> Result<CommentWrite> {
        let Some(writer) = self.comment_writer(Some(reader), target).await? else {
            return Ok(CommentWrite::Missing);
        };
        writer.submit(None, parent_id, content, review).await
    }

    /// Anonymous and repeatable. A form also binds the target to its article.
    /// Lock the publication before updating the comment, so withdrawal or
    /// recycling cannot detach it between the visibility check and increment.
    pub async fn like_comment(&self, id: i64, slug: Option<&str>) -> Result<Option<i64>> {
        let lock = match self.0 {
            Backend::Sqlite(_) => "",
            Backend::Postgres(_) => "FOR SHARE OF b",
        };
        let sql = format!(
            "UPDATE comments SET likes_count=likes_count+1
             WHERE id=$1 AND status='approved' AND post_id=(
                SELECT b.id {} JOIN comments c ON c.post_id=b.id
                WHERE c.id=$1 AND {} AND (CAST($2 AS TEXT) IS NULL OR b.slug=$2) {lock}
             ) RETURNING likes_count",
            self.article_source(),
            adjacent::VISIBLE
        );
        with_pool!(self, |pool| {
            Ok(sqlx::query_scalar(&sql)
                .bind(id)
                .bind(slug)
                .fetch_optional(pool)
                .await?)
        })
    }

    /// The account keeps its own text after withdrawal. Hide the article metadata.
    pub async fn my_comments(
        &self,
        user: &User,
        page: i64,
        size: i64,
    ) -> Result<CommentPage<MyComment>> {
        let start = offset(page, size)?;
        let sql = format!(
            "WITH mine AS (
                 SELECT id,created_at FROM comments WHERE user_id=$1 AND post_id IS NOT NULL
                   AND EXISTS (SELECT 1 FROM users WHERE id=$1 AND session_version=$2 AND is_active AND NOT is_banned)
             ), selected AS (
                 SELECT id FROM mine ORDER BY created_at DESC,id DESC LIMIT $3 OFFSET $4
             )
             SELECT totals.n,c.id,c.version,c.likes_count,c.content,c.post_id,c.created_at,c.status,c.status='approved' AS active,
                    b.title AS post_title,b.slug AS post_slug
             FROM (SELECT COUNT(*) AS n FROM mine) totals CROSS JOIN {}
             LEFT JOIN selected s ON TRUE LEFT JOIN comments c ON c.id=s.id
             LEFT JOIN posts b ON b.id=c.post_id AND {}
             ORDER BY c.created_at DESC,c.id DESC",
            self.article_clock(), adjacent::VISIBLE
        );
        with_pool!(self, |pool| {
            let rows = sqlx::query(&sql)
                .bind(user.id)
                .bind(user.session_version)
                .bind(size)
                .bind(start)
                .fetch_all(pool)
                .await?;
            let mut items = Vec::with_capacity(rows.len());
            let mut total = 0;
            for row in rows {
                total = row.try_get("n")?;
                if row.try_get::<Option<i64>, _>("id")?.is_some() {
                    items.push(MyComment::from_row(&row)?);
                }
            }
            Ok(CommentPage::new(items, total, page, size))
        })
    }

    /// One snapshot, counting likes received (including self-likes), not given.
    pub async fn account_stats(&self, user: &User) -> Result<Option<AccountStats>> {
        let sql = format!("{OWNED}
            SELECT (SELECT COUNT(*) FROM owned o JOIN post_keys k ON k.slug=o.slug) AS posts,
                   (SELECT COUNT(*) FROM comments WHERE user_id=$1 AND post_id IS NOT NULL) AS comments,
                   (SELECT COUNT(*) FROM post_likes l JOIN posts p ON p.id=l.post_id WHERE p.author_id=$1) AS likes
            FROM users WHERE id=$1 AND session_version=$2 AND is_active AND NOT is_banned");
        with_pool!(self, |pool| {
            Ok(sqlx::query_as(&sql)
                .bind(user.id)
                .bind(user.session_version)
                .fetch_optional(pool)
                .await?)
        })
    }
}
