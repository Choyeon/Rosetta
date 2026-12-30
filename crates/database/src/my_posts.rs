//! Author-only summaries. A working copy of a publication is not a second post.
use super::{Backend, Database, Term, User, adjacent};
use anyhow::{Result, ensure};
use sqlx::{FromRow, Row};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MyPostStatus {
    Published,
    Draft,
    Withdrawn,
    Scheduled,
}

#[derive(Debug)]
pub struct MyPost {
    pub post_id: Option<i64>,
    pub slug: String,
    pub title: String,
    pub status: MyPostStatus,
    pub created_at: String,
    pub published_at: Option<String>,
    pub has_draft: bool,
    pub scheduled_at: Option<String>,
    pub views: i64,
    pub reading_time: Option<i64>,
    pub category: Option<Term>,
}

pub struct MyPosts {
    pub items: Vec<MyPost>,
    pub total: i64,
    pub total_pages: i64,
}

pub(super) const OWNED: &str = "WITH owned AS (
                SELECT slug FROM posts WHERE author_id=$1
                UNION ALL
                SELECT d.slug FROM post_drafts d WHERE d.author_id=$1 AND d.post_slug IS NULL
                  AND NOT EXISTS (SELECT 1 FROM posts p WHERE p.slug=d.slug)
             )";

impl Database {
    /// Select keys before joining display columns. Both the total and the page
    /// use the same session check and snapshot, including an empty final page.
    pub async fn my_posts(&self, user: &User, page: i64, size: i64) -> Result<MyPosts> {
        ensure!(
            page > 0 && (1..=100).contains(&size),
            "invalid posts window"
        );
        let (_, published) = self.ranking_times();
        let order = match self.0 {
            Backend::Sqlite(_) => "k.created_at DESC,k.slug COLLATE BINARY",
            Backend::Postgres(_) => "k.created_at DESC,k.slug COLLATE \"C\"",
        };
        let sql = format!(
            "{OWNED}, articles AS (
                SELECT k.slug,k.created_at FROM owned o JOIN post_keys k ON k.slug=o.slug
                JOIN users u ON u.id=$1 AND u.session_version=$2 AND u.is_active AND NOT u.is_banned
             ), selected AS (
                SELECT * FROM articles k ORDER BY {order} LIMIT $3 OFFSET $4
             )
             SELECT totals.n,k.slug AS article_slug,k.created_at,b.id,
                    COALESCE(b.title,d.title) AS title,{published} AS published_at,
                    b.withdrawn,COALESCE(({visible}),FALSE) AS live,
                    b.word_count,COALESCE(b.views,0) AS views,
                    d.slug IS NOT NULL AS has_draft,d.scheduled_at,
                    t.slug,t.name,t.name_en,t.name_ja,t.name_zh_hant
             FROM (SELECT COUNT(*) AS n FROM articles) totals
             CROSS JOIN {clock}
             LEFT JOIN selected k ON TRUE
             LEFT JOIN posts b ON b.slug=k.slug AND b.author_id=$1
             LEFT JOIN post_drafts d ON d.slug=k.slug AND d.author_id=$1
             LEFT JOIN post_terms p ON p.post_slug=b.slug AND p.kind='category'
             LEFT JOIN draft_terms a ON b.id IS NULL AND a.post_slug=d.slug AND a.kind='category'
             LEFT JOIN terms t ON t.kind='category' AND t.slug=COALESCE(p.term_slug,a.term_slug)
             ORDER BY {order}",
            visible = adjacent::VISIBLE,
            clock = self.article_clock()
        );
        with_pool!(self, |pool| {
            let rows = sqlx::query(&sql)
                .bind(user.id)
                .bind(user.session_version)
                .bind(size)
                .bind((page - 1).saturating_mul(size))
                .fetch_all(pool)
                .await?;
            let mut total = 0;
            let mut items = Vec::with_capacity(rows.len());
            for row in rows {
                total = row.try_get("n")?;
                let Some(slug) = row.try_get::<Option<String>, _>("article_slug")? else {
                    continue;
                };
                let post_id: Option<i64> = row.try_get("id")?;
                let scheduled_at: Option<String> = row.try_get("scheduled_at")?;
                let status = if row.try_get("live")? {
                    MyPostStatus::Published
                } else if row.try_get::<Option<bool>, _>("withdrawn")? == Some(true) {
                    MyPostStatus::Withdrawn
                } else if post_id.is_some() || scheduled_at.is_some() {
                    MyPostStatus::Scheduled
                } else {
                    MyPostStatus::Draft
                };
                let category = row
                    .try_get::<Option<&str>, _>("slug")?
                    .map(|_| Term::from_row(&row))
                    .transpose()?;
                items.push(MyPost {
                    post_id,
                    slug,
                    status,
                    scheduled_at,
                    category,
                    title: row.try_get("title")?,
                    created_at: row.try_get("created_at")?,
                    published_at: row.try_get("published_at")?,
                    has_draft: row.try_get("has_draft")?,
                    views: row.try_get("views")?,
                    reading_time: row
                        .try_get::<Option<i64>, _>("word_count")?
                        .map(|n| (n.saturating_add(299) / 300).max(1)),
                });
            }
            Ok(MyPosts {
                items,
                total,
                total_pages: total / size + i64::from(total % size != 0),
            })
        })
    }
}
