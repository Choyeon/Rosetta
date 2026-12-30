//! Media library records and binary payloads.
//!
//! The preview server keeps uploaded bytes in the media table. This gives the
//! upload, read and delete paths one transactional store while the storage
//! contract is still small enough to migrate without a filesystem setting.

use anyhow::{Result, ensure};
use serde::Serialize;
use sqlx::FromRow;

use super::{Backend, Database};

#[derive(Clone, Debug, FromRow, Serialize)]
pub struct MediaRecord {
    pub id: i64,
    pub category: String,
    pub storage_name: String,
    pub filename: String,
    pub file_type: String,
    pub mime_type: String,
    pub file_size: i64,
    pub title: Option<String>,
    pub alt_text: Option<String>,
    pub description: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub sizes: Option<String>,
    pub uploaded_by_id: Option<i64>,
    pub uploaded_by_username: Option<String>,
    pub uploaded_by_nickname: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Clone, Debug, FromRow)]
pub struct MediaBlob {
    pub mime_type: String,
    pub content: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct NewMedia<'a> {
    pub category: &'a str,
    pub storage_name: &'a str,
    pub filename: &'a str,
    pub file_type: &'a str,
    pub mime_type: &'a str,
    pub file_size: i64,
    pub title: Option<&'a str>,
    pub alt_text: Option<&'a str>,
    pub description: Option<&'a str>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub sizes: Option<&'a str>,
    pub content: &'a [u8],
    pub uploaded_by_id: Option<i64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct MediaPage {
    pub items: Vec<MediaRecord>,
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub total_pages: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct MediaTypeStat {
    pub count: i64,
    pub size: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct MediaStats {
    pub total_count: i64,
    pub total_size: i64,
    pub type_stats: std::collections::BTreeMap<String, MediaTypeStat>,
}

const SELECT: &str = "SELECT m.id,m.category,m.storage_name,m.filename,m.file_type,
    m.mime_type,m.file_size,m.title,m.alt_text,m.description,m.width,m.height,m.sizes,
    m.uploaded_by_id,u.username AS uploaded_by_username,u.nickname AS uploaded_by_nickname,
    m.created_at,m.updated_at
    FROM media m LEFT JOIN users u ON u.id=m.uploaded_by_id";

const FILTER: &str = " WHERE ($1 IS NULL OR m.file_type=$1)
        AND ($2 IS NULL OR lower(m.filename) LIKE '%' || lower($2) || '%'
             OR lower(COALESCE(m.title,'')) LIKE '%' || lower($2) || '%'
             OR lower(COALESCE(m.description,'')) LIKE '%' || lower($2) || '%')";

impl Database {
    pub async fn list_media(
        &self,
        page: i64,
        page_size: i64,
        file_type: Option<&str>,
        search: Option<&str>,
        sort_by: &str,
        ascending: bool,
    ) -> Result<MediaPage> {
        ensure!(
            page > 0 && (1..=100).contains(&page_size),
            "invalid media window"
        );
        let column = match sort_by {
            "file_size" => "m.file_size",
            "filename" => "m.filename",
            "updated_at" => "m.updated_at",
            _ => "m.created_at",
        };
        let direction = if ascending { "ASC" } else { "DESC" };
        let count_sql = format!("SELECT COUNT(*) FROM media m{FILTER}");
        let page_sql = format!(
            "{SELECT}{FILTER} ORDER BY {column} {direction}, m.id {direction} LIMIT $3 OFFSET $4"
        );
        let offset = (page - 1).saturating_mul(page_size);
        with_pool!(self, |pool| {
            let total: i64 = sqlx::query_scalar(&count_sql)
                .bind(file_type)
                .bind(search)
                .fetch_one(pool)
                .await?;
            let items = sqlx::query_as::<_, MediaRecord>(&page_sql)
                .bind(file_type)
                .bind(search)
                .bind(page_size)
                .bind(offset)
                .fetch_all(pool)
                .await?;
            Ok(MediaPage {
                items,
                total,
                page,
                page_size,
                total_pages: total / page_size + i64::from(total % page_size != 0),
            })
        })
    }

    pub async fn media_stats(&self) -> Result<MediaStats> {
        #[derive(FromRow)]
        struct Stat {
            file_type: String,
            count: i64,
            size: i64,
        }
        with_pool!(self, |pool| {
            // PostgreSQL widens SUM(bigint) to numeric. Derive both totals
            // from this same snapshot, including the empty-library case.
            let rows = sqlx::query_as::<_, Stat>(
                "SELECT file_type,COUNT(*) AS count,CAST(SUM(file_size) AS BIGINT) AS size
                 FROM media GROUP BY file_type",
            )
            .fetch_all(pool)
            .await?;
            let total_count = rows.iter().map(|row| row.count).sum();
            let total_size = rows.iter().try_fold(0_i64, |total, row| {
                total
                    .checked_add(row.size)
                    .ok_or_else(|| anyhow::anyhow!("media size overflow"))
            })?;
            let type_stats = rows
                .into_iter()
                .map(|row| {
                    (
                        row.file_type,
                        MediaTypeStat {
                            count: row.count,
                            size: row.size,
                        },
                    )
                })
                .collect();
            Ok(MediaStats {
                total_count,
                total_size,
                type_stats,
            })
        })
    }

    pub async fn media(&self, id: i64) -> Result<Option<MediaRecord>> {
        let sql = format!("{SELECT} WHERE m.id=$1");
        with_pool!(self, |pool| {
            Ok(sqlx::query_as::<_, MediaRecord>(&sql)
                .bind(id)
                .fetch_optional(pool)
                .await?)
        })
    }

    pub async fn media_blob(
        &self,
        category: &str,
        storage_name: &str,
    ) -> Result<Option<MediaBlob>> {
        with_pool!(self, |pool| {
            Ok(sqlx::query_as::<_, MediaBlob>(
                "SELECT mime_type,content FROM media
                 WHERE category=$1 AND storage_name=$2",
            )
            .bind(category)
            .bind(storage_name)
            .fetch_optional(pool)
            .await?)
        })
    }

    pub async fn media_at_path(
        &self,
        category: &str,
        storage_name: &str,
    ) -> Result<Option<MediaRecord>> {
        let sql = format!("{SELECT} WHERE m.category=$1 AND m.storage_name=$2");
        with_pool!(self, |pool| {
            Ok(sqlx::query_as::<_, MediaRecord>(&sql)
                .bind(category)
                .bind(storage_name)
                .fetch_optional(pool)
                .await?)
        })
    }

    pub async fn insert_media(&self, media: NewMedia<'_>) -> Result<i64> {
        with_pool!(self, |pool| {
            let row: (i64,) = sqlx::query_as(
                "INSERT INTO media
                 (category,storage_name,filename,file_type,mime_type,file_size,title,alt_text,
                  description,width,height,sizes,content,uploaded_by_id)
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14)
                 RETURNING id",
            )
            .bind(media.category)
            .bind(media.storage_name)
            .bind(media.filename)
            .bind(media.file_type)
            .bind(media.mime_type)
            .bind(media.file_size)
            .bind(media.title)
            .bind(media.alt_text)
            .bind(media.description)
            .bind(media.width)
            .bind(media.height)
            .bind(media.sizes)
            .bind(media.content)
            .bind(media.uploaded_by_id)
            .fetch_one(pool)
            .await?;
            Ok(row.0)
        })
    }

    pub async fn update_media(
        &self,
        id: i64,
        title: Option<&str>,
        alt_text: Option<&str>,
        description: Option<&str>,
    ) -> Result<bool> {
        with_pool!(self, |pool| {
            let result = sqlx::query(
                "UPDATE media SET title=COALESCE($2,title),alt_text=COALESCE($3,alt_text),
                 description=COALESCE($4,description),updated_at=CURRENT_TIMESTAMP WHERE id=$1",
            )
            .bind(id)
            .bind(title)
            .bind(alt_text)
            .bind(description)
            .execute(pool)
            .await?;
            Ok(result.rows_affected() == 1)
        })
    }

    pub async fn existing_media_ids(&self, ids: &[i64]) -> Result<Vec<i64>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders = (1..=ids.len())
            .map(|n| format!("${n}"))
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!("SELECT id FROM media WHERE id IN ({placeholders}) ORDER BY id");
        with_pool!(self, |pool| {
            let mut query = sqlx::query_scalar::<_, i64>(&sql);
            for id in ids {
                query = query.bind(id);
            }
            Ok(query.fetch_all(pool).await?)
        })
    }

    pub async fn delete_media(&self, id: i64) -> Result<bool> {
        Ok(self.delete_media_batch(&[id]).await? == 1)
    }

    pub async fn delete_media_batch(&self, ids: &[i64]) -> Result<i64> {
        if ids.is_empty() {
            return Ok(0);
        }
        let placeholders = (1..=ids.len())
            .map(|n| format!("${n}"))
            .collect::<Vec<_>>()
            .join(",");
        // Keep the reference check and deletion in a single statement. Only
        // exact URL fields present in the Rust schema participate.
        let path = "('/media/' || media.category || '/' || media.storage_name)";
        let sql = format!(
            "DELETE FROM media WHERE id IN ({placeholders})
             AND NOT EXISTS (SELECT 1 FROM users WHERE avatar={path} OR cover_image={path})
             AND NOT EXISTS (SELECT 1 FROM post_series WHERE cover_image={path})
             AND NOT EXISTS (SELECT 1 FROM albums WHERE cover IN ({path}, '/api' || {path}))
             AND NOT EXISTS (SELECT 1 FROM photos WHERE url IN ({path}, '/api' || {path}))
             AND NOT EXISTS (SELECT 1 FROM seo_settings WHERE value={path})"
        );
        with_pool!(self, |pool| {
            let mut query = sqlx::query(&sql);
            for id in ids {
                query = query.bind(id);
            }
            Ok(query.execute(pool).await?.rows_affected() as i64)
        })
    }
}
