//! A folder is private to its owner. The legacy visibility flag is metadata only.
use super::{Backend, Database, FavoriteRecord, User, Writer, history};
use anyhow::Result;
use serde::Serialize;
use sqlx::FromRow;
use time::OffsetDateTime;

#[derive(Debug, FromRow, Serialize)]
pub struct FavoriteFolder {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub is_public: bool,
    pub created_at: String,
    pub count: i64,
}

#[derive(Default)]
pub struct FolderUpdate<'a> {
    pub name: Option<&'a str>,
    pub description: Option<&'a str>,
    pub is_public: Option<bool>,
}

pub enum FolderEdit<'a> {
    Update(FolderUpdate<'a>),
    Delete,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Filing<T> {
    Saved(T),
    MissingFolder,
    MissingFavorite,
}

impl Writer<'_> {
    // Lock the target before the bookmark. Deletion follows the same order.
    pub(super) async fn lock_folder(
        &mut self,
        reader: &User,
        id: i64,
        exclusive: bool,
    ) -> Result<Option<String>> {
        let lock = match self.db.0 {
            Backend::Sqlite(_) => "",
            Backend::Postgres(_) if exclusive => "FOR UPDATE OF d FOR SHARE OF u",
            Backend::Postgres(_) => "FOR SHARE OF d,u",
        };
        let sql = format!("SELECT d.name FROM favorite_folders d JOIN users u ON u.id=d.user_id
            WHERE d.id=$1 AND u.id=$2 AND u.session_version=$3 AND u.is_active AND NOT u.is_banned {lock}");
        with_tx!(self, |tx| {
            Ok(sqlx::query_scalar(&sql)
                .bind(id)
                .bind(reader.id)
                .bind(reader.session_version)
                .fetch_optional(tx)
                .await?)
        })
    }

    pub(super) async fn move_by_post(
        &mut self,
        reader: &User,
        post: i64,
        folder: Option<i64>,
    ) -> Result<Option<FavoriteRecord>> {
        with_tx!(self, |tx| {
            Ok(sqlx::query_as("UPDATE favorites SET folder_id=$1 WHERE post_id=$2 AND user_id=$3
                AND EXISTS(SELECT 1 FROM users WHERE id=$3 AND session_version=$4 AND is_active AND NOT is_banned)
                RETURNING id,user_id,post_id,folder_id,created_at,note")
                .bind(folder).bind(post).bind(reader.id).bind(reader.session_version)
                .fetch_optional(tx).await?)
        })
    }
}

impl Database {
    /// Counts include private references even when the post is no longer visible.
    pub async fn favorite_folders(&self, reader: &User) -> Result<Vec<FavoriteFolder>> {
        with_pool!(self, |pool| {
            Ok(sqlx::query_as(
                "SELECT d.id,d.name,d.description,d.is_public,d.created_at,COUNT(f.id) AS count
                FROM favorite_folders d JOIN users u ON d.user_id=u.id
                LEFT JOIN favorites f ON f.folder_id=d.id AND f.user_id=d.user_id
                WHERE u.id=$1 AND u.session_version=$2 AND u.is_active AND NOT u.is_banned
                GROUP BY d.id ORDER BY d.sort_order,d.created_at DESC,d.id DESC",
            )
            .bind(reader.id)
            .bind(reader.session_version)
            .fetch_all(pool)
            .await?)
        })
    }

    pub async fn create_favorite_folder(
        &self,
        reader: &User,
        name: &str,
        description: Option<&str>,
        public: bool,
    ) -> Result<Option<i64>> {
        with_pool!(self, |pool| {
            Ok(sqlx::query_scalar("INSERT INTO favorite_folders(user_id,name,description,is_public,created_at)
                SELECT id,$1,$2,$3,$4 FROM users WHERE id=$5 AND session_version=$6 AND is_active AND NOT is_banned
                RETURNING id")
                .bind(name).bind(description).bind(public).bind(history::timestamp(OffsetDateTime::now_utc())?)
                .bind(reader.id).bind(reader.session_version).fetch_optional(pool).await?)
        })
    }

    pub async fn edit_favorite_folder(
        &self,
        reader: &User,
        id: i64,
        edit: FolderEdit<'_>,
        matches: impl FnOnce(&str) -> bool,
    ) -> Result<bool> {
        let mut writer = self.interaction_writer().await?;
        let Some(name) = writer.lock_folder(reader, id, true).await? else {
            return Ok(false);
        };
        if !matches(&name) {
            return Ok(false);
        }
        with_tx!(writer, |tx| {
            match edit {
                FolderEdit::Update(patch) => {
                    sqlx::query(
                        "UPDATE favorite_folders SET name=COALESCE($1,name),
                        description=COALESCE($2,description),is_public=COALESCE($3,is_public)
                        WHERE id=$4 AND user_id=$5",
                    )
                    .bind(patch.name)
                    .bind(patch.description)
                    .bind(patch.is_public)
                    .bind(id)
                    .bind(reader.id)
                    .execute(tx)
                    .await?;
                }
                FolderEdit::Delete => {
                    sqlx::query(
                        "UPDATE favorites SET folder_id=NULL WHERE folder_id=$1 AND user_id=$2",
                    )
                    .bind(id)
                    .bind(reader.id)
                    .execute(&mut *tx)
                    .await?;
                    sqlx::query("DELETE FROM favorite_folders WHERE id=$1 AND user_id=$2")
                        .bind(id)
                        .bind(reader.id)
                        .execute(tx)
                        .await?;
                }
            }
        });
        writer.commit().await?;
        Ok(true)
    }

    pub async fn move_favorite_by_post(
        &self,
        reader: &User,
        post: i64,
        folder: Option<i64>,
    ) -> Result<Filing<FavoriteRecord>> {
        let mut writer = self.interaction_writer().await?;
        let folder = folder.filter(|&n| n != 0);
        if let Some(id) = folder
            && writer.lock_folder(reader, id, false).await?.is_none()
        {
            return writer.filing_error(reader, post, true).await;
        }
        let row = writer.move_by_post(reader, post, folder).await?;
        writer.commit().await?;
        Ok(row.map_or(Filing::MissingFavorite, Filing::Saved))
    }

    /// PUT, unlike PATCH by post, ignores nulls. Only a zero folder unfiles.
    pub async fn update_favorite_by_id(
        &self,
        reader: &User,
        favorite: i64,
        folder: Option<i64>,
        note: Option<&str>,
    ) -> Result<Filing<()>> {
        let mut writer = self.interaction_writer().await?;
        if let Some(id) = folder.filter(|&n| n != 0)
            && writer.lock_folder(reader, id, false).await?.is_none()
        {
            return writer.filing_error(reader, favorite, false).await;
        }
        let n = with_tx!(writer, |tx| {
            sqlx::query("UPDATE favorites SET folder_id=NULLIF(COALESCE($1,folder_id),0),
                note=COALESCE($2,note) WHERE id=$3 AND user_id=$4
                AND EXISTS(SELECT 1 FROM users WHERE id=$4 AND session_version=$5 AND is_active AND NOT is_banned)")
                .bind(folder).bind(note).bind(favorite).bind(reader.id).bind(reader.session_version)
                .execute(tx).await?.rows_affected()
        });
        writer.commit().await?;
        Ok(if n == 1 {
            Filing::Saved(())
        } else {
            Filing::MissingFavorite
        })
    }
}

impl Writer<'_> {
    // Missing references take precedence over an invalid target in the old API.
    async fn filing_error<T>(
        &mut self,
        reader: &User,
        id: i64,
        by_post: bool,
    ) -> Result<Filing<T>> {
        let key = if by_post { "post_id" } else { "id" };
        let sql = format!("SELECT EXISTS(SELECT 1 FROM favorites WHERE {key}=$1 AND user_id=$2
                AND EXISTS(SELECT 1 FROM users WHERE id=$2 AND session_version=$3 AND is_active AND NOT is_banned))");
        let saved: bool = with_tx!(self, |tx| {
            sqlx::query_scalar(&sql)
                .bind(id)
                .bind(reader.id)
                .bind(reader.session_version)
                .fetch_one(tx)
                .await?
        });
        Ok(if saved {
            Filing::MissingFolder
        } else {
            Filing::MissingFavorite
        })
    }
}
