//! Public SEO sitemap projections never load article text or author details.

use super::{Backend, Database, series::public_clock};
use anyhow::Result;
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct SitemapCheck {
    pub ok: bool,
    pub url_count: i64,
    pub errors: Vec<String>,
}

fn report(rows: Vec<(i64, String, String, i64)>) -> SitemapCheck {
    let url_count = rows.first().map_or(0, |row| row.3);
    let mut errors = Vec::new();
    for (id, title, excerpt, _) in rows {
        if title.trim().is_empty() {
            errors.push(format!("文章 #{id} 缺少标题"));
        }
        if excerpt.trim().is_empty() {
            errors.push(format!("文章 #{id} 缺少摘要"));
        }
        errors.push(format!("文章 #{id} 缺少封面图"));
        if errors.len() >= 50 {
            errors.truncate(50);
            break;
        }
    }
    SitemapCheck {
        ok: errors.is_empty(),
        url_count,
        errors,
    }
}

impl Database {
    pub(super) fn seo_timestamp(&self, field: &str) -> String {
        match self.0 {
            Backend::Sqlite(_) => format!("substr({field},1,19)"),
            Backend::Postgres(_) => {
                format!("to_char({field} AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI:SS')")
            }
        }
    }

    pub(super) fn seo_modified(&self) -> String {
        self.seo_timestamp(
            "COALESCE((SELECT r.saved_at FROM post_revisions r
            WHERE r.post_slug=b.slug ORDER BY r.revision_number DESC LIMIT 1),b.published_at)",
        )
    }

    pub async fn sitemap_check(&self) -> Result<SitemapCheck> {
        // Every v30 article lacks a cover, so at most 50 rows can contribute
        // to the first 50 diagnostics. COUNT runs before LIMIT. Revisit this
        // bound when articles acquire a cover field.
        let sql = format!(
            "SELECT p.id,p.title,p.excerpt,COUNT(*) OVER ()
             FROM posts p CROSS JOIN {} WHERE NOT p.withdrawn AND p.published_at<=clock.cutoff
             ORDER BY p.published_at DESC,p.id DESC LIMIT 50",
            public_clock(self)
        );
        with_pool!(self, |pool| {
            Ok(report(sqlx::query_as(&sql).fetch_all(pool).await?))
        })
    }

    pub async fn seo_sitemap_posts(&self) -> Result<Vec<(String, String)>> {
        let modified = self.seo_modified();
        let sql = format!(
            "SELECT b.slug,{modified} {} WHERE {}
             ORDER BY b.published_at DESC,b.id DESC",
            self.article_source(),
            super::adjacent::VISIBLE
        );
        with_pool!(self, |pool| {
            Ok(sqlx::query_as(&sql).fetch_all(pool).await?)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_keep_field_order_and_limit_the_messages_not_the_total() {
        let rows = (1..=50)
            .map(|id| (id, " ".into(), String::new(), 90))
            .collect();
        let check = report(rows);
        assert!(!check.ok);
        assert_eq!(check.url_count, 90);
        assert_eq!(check.errors.len(), 50);
        assert_eq!(
            &check.errors[..3],
            ["文章 #1 缺少标题", "文章 #1 缺少摘要", "文章 #1 缺少封面图"]
        );
        assert_eq!(check.errors[49], "文章 #17 缺少摘要");
    }
}
