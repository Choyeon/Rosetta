//! Public metadata and staff scoring for the SEO sitemap population.

use super::{Backend, Database, series::public_clock};
use anyhow::{Result, ensure};
use serde::Serialize;
use sqlx::{FromRow, Row};
use std::collections::BTreeMap;

const SETTINGS: &str = "SELECT name, value FROM seo_settings";

impl Database {
    pub async fn seo_settings(&self) -> Result<Vec<(String, String)>> {
        with_pool!(self, |pool| {
            Ok(sqlx::query_as(SETTINGS).fetch_all(pool).await?)
        })
    }

    /// Merge supplied fields and read back the same transaction's complete snapshot.
    pub async fn save_seo_settings(
        &self,
        fields: &BTreeMap<String, String>,
    ) -> Result<Vec<(String, String)>> {
        with_pool!(self, |pool| {
            let mut tx = pool.begin().await?;
            for (name, value) in fields {
                sqlx::query(
                    "INSERT INTO seo_settings (name, value) VALUES ($1, $2)
                     ON CONFLICT (name) DO UPDATE SET value = excluded.value",
                )
                .bind(name)
                .bind(value)
                .execute(&mut *tx)
                .await?;
            }
            let rows = sqlx::query_as(SETTINGS).fetch_all(&mut *tx).await?;
            tx.commit().await?;
            Ok(rows)
        })
    }
}

#[derive(FromRow)]
pub struct SeoArticle {
    pub slug: String,
    pub title: String,
    pub excerpt: String,
    pub published: String,
    pub modified: String,
    pub author_id: Option<i64>,
    pub username: Option<String>,
    pub nickname: Option<String>,
    pub category: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct SeoScores {
    pub items: Vec<SeoScore>,
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub total_pages: i64,
}

#[derive(Debug, Serialize)]
pub struct SeoScore {
    pub id: i64,
    pub slug: String,
    pub title: String,
    pub score: i32,
    pub suggestions: Vec<&'static str>,
}

#[derive(FromRow)]
struct Points {
    id: i64,
    slug: String,
    title: String,
    score: i32,
    headline: i32,
    summary: i32,
    content: i32,
    tags: i32,
}

impl From<Points> for SeoScore {
    fn from(p: Points) -> Self {
        let mut suggestions = Vec::new();
        let title = match p.headline {
            0 => {
                suggestions.push("补充文章标题");
                format!("#{}", p.id)
            }
            10 => {
                suggestions.push("标题长度建议控制在 10–60 字符");
                p.title
            }
            _ => p.title,
        };
        if p.summary == 0 {
            suggestions.push("补充文章摘要（excerpt）");
        }
        // Posts have no cover field yet. A profile or series image doesn't qualify.
        suggestions.push("添加封面图以提升点击率");
        match p.content {
            0 => suggestions.push("正文过短，建议不少于 300 字"),
            10 => suggestions.push("正文偏短，建议不少于 300 字"),
            _ => {}
        }
        if p.tags == 0 {
            suggestions.push("为文章添加至少一个标签");
        }
        Self {
            id: p.id,
            slug: p.slug,
            title,
            score: p.score,
            suggestions,
        }
    }
}

impl Database {
    /// Resolve visibility, byline, category and revision without reading the body
    /// or looking up a potentially reassigned slug in a second snapshot.
    pub async fn seo_article(&self, id: i64) -> Result<Option<SeoArticle>> {
        let sql = format!(
            "SELECT b.slug,b.title,b.excerpt,{} AS published,{} AS modified,
                    u.id AS author_id,u.username,u.nickname,c.name AS category
             {} {}
             LEFT JOIN post_terms a ON a.post_slug=b.slug AND a.kind='category'
             LEFT JOIN terms c ON c.kind=a.kind AND c.slug=a.term_slug
             WHERE b.id=$1 AND {}",
            self.seo_timestamp("b.published_at"),
            self.seo_modified(),
            self.article_source(),
            super::authors::PUBLIC_BYLINE,
            super::adjacent::VISIBLE
        );
        with_pool!(self, |pool| {
            Ok(sqlx::query_as(&sql).bind(id).fetch_optional(pool).await?)
        })
    }

    pub async fn seo_scores(&self, page: i64, page_size: i64) -> Result<SeoScores> {
        ensure!(
            page > 0 && (1..=100).contains(&page_size),
            "invalid SEO window"
        );
        // Score before pagination. Keep raw text out of the sort and preserve
        // the total even for an empty page, in the same statement snapshot.
        let sql = format!(
            "WITH points AS (
                SELECT p.id,p.published_at,
                    CASE WHEN p.title='' THEN 0 WHEN length(p.title) BETWEEN 10 AND 60 THEN 25 ELSE 10 END AS headline,
                    CASE WHEN p.excerpt='' THEN 0 ELSE 20 END AS summary,
                    CASE WHEN length(substr(p.body,1,300))=300 THEN 20
                         WHEN length(substr(p.body,1,100))=100 THEN 10 ELSE 0 END AS content,
                    CASE WHEN EXISTS (SELECT 1 FROM post_terms t WHERE t.post_slug=p.slug AND t.kind='tag')
                         THEN 15 ELSE 0 END AS tags
                FROM posts p CROSS JOIN {}
                WHERE NOT p.withdrawn AND p.published_at<=clock.cutoff
             ), selected AS (
                SELECT *, headline+summary+content+tags AS score FROM points
                ORDER BY score,published_at DESC,id DESC LIMIT $1 OFFSET $2
             )
             SELECT totals.n,s.*,p.slug,p.title FROM (SELECT COUNT(*) AS n FROM points) totals
             LEFT JOIN selected s ON TRUE LEFT JOIN posts p ON p.id=s.id
             ORDER BY s.score,s.published_at DESC,s.id DESC",
            public_clock(self)
        );
        with_pool!(self, |pool| {
            let rows = sqlx::query(&sql)
                .bind(page_size)
                .bind((page - 1).saturating_mul(page_size))
                .fetch_all(pool)
                .await?;
            let total: i64 = rows.first().ok_or(sqlx::Error::RowNotFound)?.try_get("n")?;
            let mut items = Vec::with_capacity(rows.len());
            for row in &rows {
                if row.try_get::<Option<i64>, _>("id")?.is_some() {
                    items.push(Points::from_row(row)?.into());
                }
            }
            Ok(SeoScores {
                items,
                total,
                page,
                page_size,
                total_pages: total / page_size + i64::from(total % page_size != 0),
            })
        })
    }
}
