//! Article series storage and the public chapter projection.

use anyhow::{Result, ensure};
use serde::Serialize;
use sqlx::FromRow;

use super::{Backend, Database, PostLink};

/// Only the displayed chapter data participates in the article cache key.
#[derive(Debug, PartialEq, Eq, Hash)]
pub struct SeriesBrief {
    pub id: i64,
    pub slug: String,
    pub title: String,
    pub title_en: String,
    pub title_ja: String,
    pub title_zh_hant: String,
    pub post_count: i64,
    pub position: i64,
    pub prev: Option<PostLink>,
    pub next: Option<PostLink>,
}

const CHAPTER_ORDER: &str = "p.series_order, p.published_at DESC, p.id DESC";

pub(super) const BRIEF_FIELDS: &str = "
    book.id AS book_id,book.slug AS book_slug,book.title AS book_title,
    book.title_en,book.title_ja,book.title_zh_hant,
    chapter.chapter_count,chapter.chapter_position,
    chapter.prior_slug,chapter.prior_title,chapter.following_slug,chapter.following_title";

// Restrict the window to the anchor's active series before computing neighbors.
// No body, draft, hidden chapter or view counter is needed for a cache probe.
pub(super) fn brief_join(db: &Database) -> String {
    format!(
        "LEFT JOIN post_series book ON book.id=b.series_id AND book.is_active
         LEFT JOIN (
           SELECT p.id, COUNT(*) OVER () AS chapter_count,
                  ROW_NUMBER() OVER chapters AS chapter_position,
                  LAG(p.slug) OVER chapters AS prior_slug, LAG(p.title) OVER chapters AS prior_title,
                  LEAD(p.slug) OVER chapters AS following_slug, LEAD(p.title) OVER chapters AS following_title
           FROM posts p CROSS JOIN {}
           WHERE p.series_id = (SELECT anchor.series_id FROM posts anchor
             JOIN post_series s ON s.id=anchor.series_id AND s.is_active WHERE anchor.slug=$1)
             AND NOT p.withdrawn AND p.published_at<=clock.cutoff
           WINDOW chapters AS (ORDER BY {CHAPTER_ORDER})
         ) chapter ON chapter.id=b.id",
        public_clock(db)
    )
}

#[derive(Clone, Debug, Default, Serialize, FromRow)]
pub struct Series {
    pub id: i64,
    pub title: String,
    pub title_en: String,
    pub title_ja: String,
    pub title_zh_hant: String,
    pub description: Option<String>,
    pub description_en: Option<String>,
    pub description_ja: Option<String>,
    pub description_zh_hant: Option<String>,
    pub slug: String,
    pub cover_image: Option<String>,
    pub is_active: bool,
    pub sort_order: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Clone, Debug, Serialize, FromRow)]
pub struct SeriesCount {
    #[sqlx(flatten)]
    pub series: Series,
    pub post_count: i64,
}

#[derive(Clone, Debug, Serialize, FromRow)]
pub struct SeriesChapter {
    pub id: i64,
    pub title: String,
    pub slug: String,
    pub series_order: i64,
    pub cover_image: Option<String>,
    pub views: i64,
    pub published_at: String,
    pub word_count: i64,
}

#[derive(Clone, Debug, Default)]
pub struct SeriesInput {
    pub title: String,
    pub title_en: String,
    pub title_ja: String,
    pub title_zh_hant: String,
    pub description: Option<String>,
    pub description_en: Option<String>,
    pub description_ja: Option<String>,
    pub description_zh_hant: Option<String>,
    pub slug: String,
    pub cover_image: Option<String>,
    pub is_active: bool,
    pub sort_order: i64,
}

#[derive(Clone, Debug, Serialize, FromRow)]
pub struct SeriesSuggestion {
    pub id: i64,
    pub title: String,
    pub slug: String,
}

const SERIES_FIELDS: &str = "id,title,title_en,title_ja,title_zh_hant,description,description_en,description_ja,description_zh_hant,slug,cover_image,is_active,sort_order,created_at,updated_at";

pub(super) fn public_clock(db: &Database) -> &'static str {
    match db.0 {
        Backend::Sqlite(_) => "(SELECT strftime('%Y-%m-%d %H:%M:%f','now') AS cutoff) clock",
        Backend::Postgres(_) => "(SELECT statement_timestamp() AS cutoff) clock",
    }
}

fn chapter_published(db: &Database) -> &'static str {
    match db.0 {
        Backend::Sqlite(_) => "p.published_at",
        Backend::Postgres(_) => {
            "to_char(p.published_at AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI:SS')"
        }
    }
}

impl Database {
    pub async fn series_list(&self, public: bool) -> Result<Vec<SeriesCount>> {
        let fields = SERIES_FIELDS
            .split(',')
            .map(|name| format!("s.{name}"))
            .collect::<Vec<_>>()
            .join(",");
        let sql = if public {
            format!(
                "SELECT {fields}, COUNT(p.id) AS post_count
                 FROM post_series s CROSS JOIN {clock}
                 LEFT JOIN posts p ON p.series_id=s.id AND NOT p.withdrawn AND p.published_at<=clock.cutoff
                 WHERE s.is_active GROUP BY s.id HAVING COUNT(p.id)>0 ORDER BY s.sort_order,s.created_at DESC,s.id DESC",
                clock = public_clock(self),
            )
        } else {
            format!(
                "SELECT {fields}, COUNT(p.id) + (SELECT COUNT(*) FROM post_drafts d WHERE d.series_id=s.id AND d.post_slug IS NULL) AS post_count
                 FROM post_series s LEFT JOIN posts p ON p.series_id=s.id
                 GROUP BY s.id ORDER BY s.sort_order,s.created_at DESC,s.id DESC"
            )
        };
        with_pool!(self, |pool| {
            Ok(sqlx::query_as::<_, SeriesCount>(&sql)
                .fetch_all(pool)
                .await?)
        })
    }

    pub async fn series(&self, slug: &str, public: bool) -> Result<Option<Series>> {
        let sql = format!(
            "SELECT {SERIES_FIELDS} FROM post_series WHERE slug=$1{}",
            if public { " AND is_active" } else { "" }
        );
        with_pool!(self, |pool| {
            Ok(sqlx::query_as::<_, Series>(&sql)
                .bind(slug)
                .fetch_optional(pool)
                .await?)
        })
    }

    pub async fn series_by_id(&self, id: i64) -> Result<Option<Series>> {
        with_pool!(self, |pool| {
            Ok(sqlx::query_as::<_, Series>(&format!(
                "SELECT {SERIES_FIELDS} FROM post_series WHERE id=$1"
            ))
            .bind(id)
            .fetch_optional(pool)
            .await?)
        })
    }

    pub async fn series_post_count(&self, id: i64) -> Result<i64> {
        with_pool!(self, |pool| {
            Ok(
                sqlx::query_scalar("SELECT (SELECT COUNT(*) FROM posts WHERE series_id=$1) + (SELECT COUNT(*) FROM post_drafts WHERE series_id=$1 AND post_slug IS NULL)")
                    .bind(id)
                    .fetch_one(pool)
                    .await?,
            )
        })
    }

    pub async fn series_chapters(&self, id: i64, public: bool) -> Result<Vec<SeriesChapter>> {
        let visible = if public {
            " AND NOT p.withdrawn AND p.published_at <= clock.cutoff AND EXISTS (SELECT 1 FROM post_series s WHERE s.id=p.series_id AND s.is_active)".to_owned()
        } else {
            String::new()
        };
        let clock = if public {
            format!(" CROSS JOIN {}", public_clock(self))
        } else {
            String::new()
        };
        let sql = format!(
            "SELECT p.id,p.title,p.slug,p.series_order,CAST(NULL AS TEXT) AS cover_image,p.views,p.word_count,
                    {} AS published_at
             FROM posts p{} WHERE p.series_id=$1{} ORDER BY {CHAPTER_ORDER}",
            chapter_published(self), clock, visible
        );
        with_pool!(self, |pool| {
            Ok(sqlx::query_as::<_, SeriesChapter>(&sql)
                .bind(id)
                .fetch_all(pool)
                .await?)
        })
    }

    pub async fn create_series(&self, input: &SeriesInput) -> Result<Option<Series>> {
        ensure!(
            !input.slug.trim().is_empty() && !input.title.trim().is_empty(),
            "empty series field"
        );
        let sql = "INSERT INTO post_series
            (title,title_en,title_ja,title_zh_hant,description,description_en,description_ja,description_zh_hant,slug,cover_image,is_active,sort_order)
            VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12) ON CONFLICT(slug) DO NOTHING";
        with_pool!(self, |pool| {
            let result = sqlx::query(sql)
                .bind(&input.title)
                .bind(&input.title_en)
                .bind(&input.title_ja)
                .bind(&input.title_zh_hant)
                .bind(&input.description)
                .bind(&input.description_en)
                .bind(&input.description_ja)
                .bind(&input.description_zh_hant)
                .bind(&input.slug)
                .bind(&input.cover_image)
                .bind(input.is_active)
                .bind(input.sort_order)
                .execute(pool)
                .await?;
            if result.rows_affected() == 0 {
                return Ok(None);
            }
            Ok(Some(
                sqlx::query_as::<_, Series>(&format!(
                    "SELECT {SERIES_FIELDS} FROM post_series WHERE slug=$1"
                ))
                .bind(&input.slug)
                .fetch_one(pool)
                .await?,
            ))
        })
    }

    pub async fn update_series(&self, id: i64, input: &SeriesInput) -> Result<Option<Series>> {
        let sql = "UPDATE post_series SET title=$2,title_en=$3,title_ja=$4,title_zh_hant=$5,
            description=$6,description_en=$7,description_ja=$8,description_zh_hant=$9,slug=$10,
            cover_image=$11,is_active=$12,sort_order=$13,updated_at=CURRENT_TIMESTAMP WHERE id=$1";
        with_pool!(self, |pool| {
            let result = sqlx::query(sql)
                .bind(id)
                .bind(&input.title)
                .bind(&input.title_en)
                .bind(&input.title_ja)
                .bind(&input.title_zh_hant)
                .bind(&input.description)
                .bind(&input.description_en)
                .bind(&input.description_ja)
                .bind(&input.description_zh_hant)
                .bind(&input.slug)
                .bind(&input.cover_image)
                .bind(input.is_active)
                .bind(input.sort_order)
                .execute(pool)
                .await?;
            if result.rows_affected() == 0 {
                return Ok(None);
            }
            Ok(Some(
                sqlx::query_as::<_, Series>(&format!(
                    "SELECT {SERIES_FIELDS} FROM post_series WHERE id=$1"
                ))
                .bind(id)
                .fetch_one(pool)
                .await?,
            ))
        })
    }

    pub async fn delete_series(&self, id: i64) -> Result<bool> {
        with_pool!(self, |pool| {
            Ok(sqlx::query("DELETE FROM post_series WHERE id=$1")
                .bind(id)
                .execute(pool)
                .await?
                .rows_affected()
                == 1)
        })
    }

    pub async fn toggle_series(&self, id: i64) -> Result<Option<Series>> {
        with_pool!(self, |pool| {
            let result = sqlx::query("UPDATE post_series SET is_active=NOT is_active,updated_at=CURRENT_TIMESTAMP WHERE id=$1")
                .bind(id).execute(pool).await?;
            if result.rows_affected() == 0 {
                return Ok(None);
            }
            Ok(Some(
                sqlx::query_as::<_, Series>(&format!(
                    "SELECT {SERIES_FIELDS} FROM post_series WHERE id=$1"
                ))
                .bind(id)
                .fetch_one(pool)
                .await?,
            ))
        })
    }

    pub async fn set_post_series(
        &self,
        slug: &str,
        series_id: Option<i64>,
        order: i64,
    ) -> Result<bool> {
        if let Some(id) = series_id {
            let exists: bool = with_pool!(self, |pool| {
                Ok::<bool, sqlx::Error>(
                    sqlx::query_scalar::<_, bool>(
                        "SELECT EXISTS(SELECT 1 FROM post_series WHERE id=$1)",
                    )
                    .bind(id)
                    .fetch_one(pool)
                    .await?,
                )
            })?;
            ensure!(exists, "unknown series");
        }
        with_pool!(self, |pool| {
            Ok(sqlx::query(
            "UPDATE posts SET series_id=$2,series_order=CASE WHEN $2 IS NULL THEN 0 ELSE $3 END WHERE slug=$1")
            .bind(slug).bind(series_id).bind(order).execute(pool).await?.rows_affected() == 1)
        })
    }

    pub async fn series_suggestions(&self, query: &str) -> Result<Vec<SeriesSuggestion>> {
        let sql = format!(
            "WITH matching_series AS (
               SELECT id FROM post_series WHERE is_active AND (lower(title) LIKE $1 OR lower(title_en) LIKE $1
                 OR lower(title_ja) LIKE $1 OR lower(title_zh_hant) LIKE $1 OR lower(slug) LIKE $1)
               ORDER BY sort_order,id LIMIT 8
             ), matching_categories AS (
               SELECT slug FROM terms WHERE kind='category' AND (lower(name) LIKE $1 OR lower(name_en) LIKE $1
                 OR lower(name_ja) LIKE $1 OR lower(name_zh_hant) LIKE $1 OR lower(slug) LIKE $1)
               ORDER BY slug LIMIT 4
             )
             SELECT p.id,p.title,p.slug FROM posts p CROSS JOIN {}
             LEFT JOIN matching_series s ON s.id=p.series_id
             LEFT JOIN post_terms t ON t.post_slug=p.slug AND t.kind='category'
             LEFT JOIN matching_categories c ON c.slug=t.term_slug
             WHERE NOT p.withdrawn AND p.published_at<=clock.cutoff
               AND (s.id IS NOT NULL OR c.slug IS NOT NULL OR lower(p.title) LIKE $1)
             ORDER BY CASE WHEN s.id IS NOT NULL THEN 1 WHEN c.slug IS NOT NULL THEN 2 ELSE 3 END,
                      p.published_at DESC,p.id DESC LIMIT 8", public_clock(self));
        with_pool!(self, |pool| {
            Ok(sqlx::query_as::<_, SeriesSuggestion>(&sql)
                .bind(format!("%{}%", query.to_lowercase()))
                .fetch_all(pool)
                .await?)
        })
    }
}
