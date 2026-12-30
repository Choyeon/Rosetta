//! Albums own photo records, never the underlying media.
use super::{Backend, Database};
use anyhow::{Result, ensure};
use serde::Serialize;
use sqlx::FromRow;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

#[derive(Debug, Serialize, FromRow)]
pub struct Album {
    pub id: i64,
    pub title: String,
    pub description: Option<String>,
    pub cover: Option<String>,
    pub is_published: bool,
    pub sort_order: i64,
    pub created_at: String,
    pub updated_at: String,
    pub photo_count: i64,
}

#[derive(Debug, Serialize, FromRow)]
pub struct Photo {
    pub id: i64,
    pub album_id: i64,
    pub title: Option<String>,
    pub description: Option<String>,
    pub url: String,
    pub original_url: String,
    pub thumbnail_url: Option<String>,
    pub sort_order: i64,
    pub created_at: String,
}

#[derive(Debug)]
pub struct AlbumFields<'a> {
    pub title: &'a str,
    pub description: Option<&'a str>,
    pub cover: Option<&'a str>,
    pub is_published: bool,
    pub sort_order: i64,
}

#[derive(Debug)]
pub struct PhotoFields<'a> {
    pub album_id: i64,
    pub title: Option<&'a str>,
    pub description: Option<&'a str>,
    pub url: &'a str,
    pub sort_order: i64,
}

#[derive(Serialize)]
pub struct GalleryPage<T> {
    pub items: Vec<T>,
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub total_pages: i64,
}

impl<T> GalleryPage<T> {
    fn new(items: Vec<T>, total: i64, page: i64, page_size: i64) -> Self {
        Self {
            items,
            total,
            page,
            page_size,
            total_pages: (total + page_size - 1) / page_size,
        }
    }
}

fn offset(page: i64, size: i64) -> Result<i64> {
    ensure!(
        page > 0 && (1..=100).contains(&size),
        "invalid gallery pagination"
    );
    Ok((page - 1).saturating_mul(size))
}

// Keep the stored cover separate from the first-photo fallback used on read.
const ALBUM: &str =
    "SELECT a.id,a.title,a.description,a.is_published,a.sort_order,a.created_at,a.updated_at,
 (SELECT COUNT(*) FROM photos p WHERE p.album_id=a.id) AS photo_count, ";
const COVER: &str = "COALESCE(NULLIF(a.cover,''),(SELECT p.url FROM photos p
 WHERE p.album_id=a.id ORDER BY p.sort_order,p.id LIMIT 1)) AS cover";
const FILTER: &str = " FROM albums a WHERE ($1 IS NULL OR a.is_published=$1)";

// Project only the sizes metadata. Neither the full media blob nor a supplied
// thumbnail placeholder belongs in the gallery response.
const PHOTO: &str = "SELECT p.id,p.album_id,p.title,p.description,p.url,p.url AS original_url,
 p.sort_order,p.created_at,m.sizes AS thumbnail_url FROM photos p
 LEFT JOIN media m ON m.category='uploads' AND p.url='/media/uploads/' || m.storage_name";

fn thumbnail(photo: &mut Photo) {
    let Some(sizes) = photo.thumbnail_url.take() else {
        return;
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&sizes) else {
        return;
    };
    photo.thumbnail_url = ["thumbnail", "medium", "large"]
        .iter()
        .filter_map(|key| value[*key]["url"].as_str())
        .find(|url| !url.is_empty())
        .filter(|url| *url != photo.url && url.chars().count() <= 500)
        .map(str::to_owned);
}

impl Database {
    pub async fn albums(
        &self,
        page: i64,
        size: i64,
        published: Option<bool>,
    ) -> Result<GalleryPage<Album>> {
        let start = offset(page, size)?;
        let sql = format!(
            "{ALBUM}{COVER}{FILTER} ORDER BY a.sort_order,a.created_at DESC,a.id DESC LIMIT $2 OFFSET $3"
        );
        let count = format!("SELECT COUNT(*){FILTER}");
        with_pool!(self, |pool| {
            let total = sqlx::query_scalar(&count)
                .bind(published)
                .fetch_one(pool)
                .await?;
            let items = sqlx::query_as(&sql)
                .bind(published)
                .bind(size)
                .bind(start)
                .fetch_all(pool)
                .await?;
            Ok(GalleryPage::new(items, total, page, size))
        })
    }

    /// Staff edits must start from the raw value, including an unset cover.
    pub async fn album(&self, id: i64, public: bool) -> Result<Option<Album>> {
        let cover = if public { COVER } else { "a.cover" };
        let sql =
            format!("{ALBUM}{cover} FROM albums a WHERE a.id=$1 AND (NOT $2 OR a.is_published)");
        with_pool!(self, |pool| {
            Ok(sqlx::query_as(&sql)
                .bind(id)
                .bind(public)
                .fetch_optional(pool)
                .await?)
        })
    }

    pub async fn save_album(
        &self,
        id: Option<i64>,
        author: i64,
        fields: AlbumFields<'_>,
    ) -> Result<Option<i64>> {
        let now = OffsetDateTime::now_utc().format(&Rfc3339)?;
        let sql = if id.is_some() {
            "UPDATE albums SET title=$1,description=$2,cover=$3,is_published=$4,sort_order=$5,updated_at=$6
             WHERE id=$7 RETURNING id"
        } else {
            "INSERT INTO albums(title,description,cover,is_published,sort_order,created_at,updated_at,author_id)
             VALUES($1,$2,$3,$4,$5,$6,$6,$7) RETURNING id"
        };
        with_pool!(self, |pool| {
            Ok(sqlx::query_scalar(sql)
                .bind(fields.title)
                .bind(fields.description)
                .bind(fields.cover)
                .bind(fields.is_published)
                .bind(fields.sort_order)
                .bind(now)
                .bind(id.unwrap_or(author))
                .fetch_optional(pool)
                .await?)
        })
    }

    pub async fn delete_album(&self, id: i64) -> Result<bool> {
        with_pool!(self, |pool| {
            Ok(sqlx::query("DELETE FROM albums WHERE id=$1")
                .bind(id)
                .execute(pool)
                .await?
                .rows_affected()
                == 1)
        })
    }

    pub async fn public_photos(&self, album: i64) -> Result<Vec<Photo>> {
        let sql = format!(
            "{PHOTO} JOIN albums a ON a.id=p.album_id WHERE a.is_published AND a.id=$1 ORDER BY p.sort_order,p.id"
        );
        with_pool!(self, |pool| {
            let mut photos = sqlx::query_as(&sql).bind(album).fetch_all(pool).await?;
            photos.iter_mut().for_each(thumbnail);
            Ok(photos)
        })
    }

    pub async fn album_photos(
        &self,
        album: &Album,
        page: i64,
        size: i64,
    ) -> Result<GalleryPage<Photo>> {
        let start = offset(page, size)?;
        let sql =
            format!("{PHOTO} WHERE p.album_id=$1 ORDER BY p.sort_order,p.id LIMIT $2 OFFSET $3");
        with_pool!(self, |pool| {
            let mut photos = sqlx::query_as(&sql)
                .bind(album.id)
                .bind(size)
                .bind(start)
                .fetch_all(pool)
                .await?;
            photos.iter_mut().for_each(thumbnail);
            Ok(GalleryPage::new(photos, album.photo_count, page, size))
        })
    }

    pub async fn photo(&self, id: i64) -> Result<Option<Photo>> {
        let sql = format!("{PHOTO} WHERE p.id=$1");
        with_pool!(self, |pool| {
            let mut item = sqlx::query_as(&sql).bind(id).fetch_optional(pool).await?;
            if let Some(photo) = &mut item {
                thumbnail(photo);
            }
            Ok(item)
        })
    }

    pub async fn save_photo(
        &self,
        id: Option<i64>,
        fields: PhotoFields<'_>,
    ) -> Result<Option<i64>> {
        let sql = if id.is_some() {
            "UPDATE photos SET album_id=$1,title=$2,description=$3,url=$4,sort_order=$5
             WHERE id=$6 AND EXISTS(SELECT 1 FROM albums WHERE id=$1) RETURNING id"
        } else {
            "INSERT INTO photos(album_id,title,description,url,sort_order,created_at)
             SELECT id,$2,$3,$4,$5,$6 FROM albums WHERE id=$1 RETURNING id"
        };
        with_pool!(self, |pool| {
            let q = sqlx::query_scalar(sql)
                .bind(fields.album_id)
                .bind(fields.title)
                .bind(fields.description)
                .bind(fields.url)
                .bind(fields.sort_order);
            let q = match id {
                Some(id) => q.bind(id),
                None => q.bind(OffsetDateTime::now_utc().format(&Rfc3339)?),
            };
            Ok(q.fetch_optional(pool).await?)
        })
    }

    pub async fn delete_photos(&self, ids: &[i64]) -> Result<Vec<i64>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        // Chunk within one transaction so a large selection stays atomic even
        // on SQLite installations with a low bind-parameter limit.
        with_pool!(self, |pool| {
            let mut tx = pool.begin().await?;
            let mut deleted = Vec::new();
            for chunk in ids.chunks(500) {
                let keys = (1..=chunk.len())
                    .map(|i| format!("${i}"))
                    .collect::<Vec<_>>()
                    .join(",");
                let sql = format!("DELETE FROM photos WHERE id IN ({keys}) RETURNING id");
                let mut q = sqlx::query_scalar::<_, i64>(&sql);
                for id in chunk {
                    q = q.bind(id);
                }
                deleted.extend(q.fetch_all(&mut *tx).await?);
            }
            tx.commit().await?;
            deleted.sort_unstable();
            Ok(deleted)
        })
    }
}
