//! Private bookmarks. A record belongs to a publication, never to its address.
use super::{Backend, Database, ReadingTarget, Term, User, Writer, adjacent, history};
use anyhow::{Result, ensure};
use sqlx::{FromRow, Row};
use std::collections::BTreeMap;
use time::OffsetDateTime;

#[derive(Clone, Copy)]
pub enum FavoriteAction<'a> {
    Add {
        note: Option<&'a str>,
        folder_id: Option<i64>,
    },
    Remove,
}

#[derive(Debug, PartialEq, Eq)]
pub enum FavoriteChange {
    Added,
    Duplicate,
    Removed,
    NotSaved,
    MissingPost,
    MissingFolder,
}

#[derive(Debug)]
pub struct Favorite {
    pub id: i64,
    pub created_at: String,
    pub note: Option<String>,
    pub folder_id: Option<i64>,
    pub post_id: i64,
    pub slug: String,
    pub generation: i64,
    pub title: String,
    pub published_at: String,
    pub views: i64,
    pub word_count: i64,
    pub category: Option<Term>,
}

pub struct FavoritePage {
    pub items: Vec<Favorite>,
    pub total: i64,
    pub total_pages: i64,
}

/// The private row returned by a note or folder update.
#[derive(serde::Serialize, Debug, FromRow, PartialEq, Eq)]
pub struct FavoriteRecord {
    pub id: i64,
    pub user_id: i64,
    pub post_id: i64,
    pub created_at: String,
    pub note: Option<String>,
    pub folder_id: Option<i64>,
}

pub enum FavoriteEdit<'a> {
    Move(Option<i64>),
    Note(Option<&'a str>),
    Remove,
}

impl Writer<'_> {
    async fn set_note(
        &mut self,
        reader: &User,
        post_id: i64,
        note: Option<&str>,
    ) -> Result<Option<FavoriteRecord>> {
        // favorites_live makes this a single row. RETURNING keeps the reply
        // tied to this edit even when another connection immediately edits it.
        with_tx!(self, |tx| {
            Ok(sqlx::query_as(
                "UPDATE favorites SET note=$1 WHERE post_id=$2 AND user_id=$3
                 AND EXISTS(SELECT 1 FROM users WHERE id=$3 AND session_version=$4
                            AND is_active AND NOT is_banned)
                 RETURNING id,user_id,post_id,created_at,note,folder_id",
            )
            .bind(note)
            .bind(post_id)
            .bind(reader.id)
            .bind(reader.session_version)
            .fetch_optional(tx)
            .await?)
        })
    }

    async fn remove_record(&mut self, reader: &User, favorite_id: i64) -> Result<bool> {
        with_tx!(self, |tx| {
            Ok(sqlx::query(
                "DELETE FROM favorites WHERE id=$1 AND user_id=$2
                 AND EXISTS(SELECT 1 FROM users WHERE id=$2 AND session_version=$3
                            AND is_active AND NOT is_banned)",
            )
            .bind(favorite_id)
            .bind(reader.id)
            .bind(reader.session_version)
            .execute(tx)
            .await?
            .rows_affected()
                == 1)
        })
    }
}

impl Database {
    /// A withdrawn publication still has a post_id. A recycled one does not.
    pub async fn update_favorite_note(
        &self,
        reader: &User,
        post_id: i64,
        note: Option<&str>,
    ) -> Result<Option<FavoriteRecord>> {
        let mut writer = self.writer().await?;
        let record = writer.set_note(reader, post_id, note).await?;
        writer.commit().await?;
        Ok(record)
    }

    /// Also allows the owner to discard an inaccessible or recycled bookmark.
    pub async fn remove_favorite_by_id(
        &self,
        reader: &User,
        favorite_id: i64,
    ) -> Result<FavoriteChange> {
        let mut writer = self.writer().await?;
        let removed = writer.remove_record(reader, favorite_id).await?;
        writer.commit().await?;
        Ok(if removed {
            FavoriteChange::Removed
        } else {
            FavoriteChange::NotSaved
        })
    }

    /// Check the list snapshot while holding the publication and bookmark locks.
    /// A delayed form must not overwrite a newer note or a replacement record.
    pub async fn edit_visible_favorite(
        &self,
        reader: &User,
        favorite_id: i64,
        edit: FavoriteEdit<'_>,
        matches: impl FnOnce(&str, i64, Option<&str>, Option<i64>) -> bool,
    ) -> Result<bool> {
        let mut writer = self.interaction_writer().await?;
        if let FavoriteEdit::Move(Some(folder)) = edit
            && writer.lock_folder(reader, folder, false).await?.is_none()
        {
            return Ok(false);
        }
        let lock = match self.0 {
            Backend::Sqlite(_) => "",
            Backend::Postgres(_) => "FOR UPDATE OF b,f FOR SHARE OF u",
        };
        let sql = format!(
            "SELECT b.id,b.slug,b.generation,f.note,f.folder_id {}
             JOIN favorites f ON f.post_id=b.id JOIN users u ON u.id=f.user_id
             WHERE f.id=$1 AND f.user_id=$2 AND u.session_version=$3
               AND u.is_active AND NOT u.is_banned AND {} {lock}",
            self.article_source(),
            adjacent::VISIBLE
        );
        let row = with_tx!(writer, |tx| {
            sqlx::query_as::<_, (i64, String, i64, Option<String>, Option<i64>)>(&sql)
                .bind(favorite_id)
                .bind(reader.id)
                .bind(reader.session_version)
                .fetch_optional(tx)
                .await?
        });
        let Some((post_id, slug, generation, note, folder)) = row else {
            return Ok(false);
        };
        if !matches(&slug, generation, note.as_deref(), folder) {
            return Ok(false);
        }
        let changed = match edit {
            FavoriteEdit::Move(target) => writer
                .move_by_post(reader, post_id, target)
                .await?
                .is_some(),
            FavoriteEdit::Note(value) => writer.set_note(reader, post_id, value).await?.is_some(),
            FavoriteEdit::Remove => writer.remove_record(reader, favorite_id).await?,
        };
        writer.commit().await?;
        Ok(changed)
    }

    pub async fn change_favorite(
        &self,
        reader: &User,
        target: ReadingTarget<'_>,
        action: FavoriteAction<'_>,
    ) -> Result<FavoriteChange> {
        use FavoriteChange::*;
        // The legacy numeric delete can erase one's own reference even after
        // withdrawal. It returns no article data and never matches a recycled row.
        if let (ReadingTarget::Id(id), FavoriteAction::Remove) = (target, action) {
            let removed = with_pool!(self, |pool| {
                sqlx::query(
                    "DELETE FROM favorites WHERE post_id=$1 AND user_id=$2
                    AND EXISTS(SELECT 1 FROM users WHERE id=$2 AND session_version=$3
                               AND is_active AND NOT is_banned)",
                )
                .bind(id)
                .bind(reader.id)
                .bind(reader.session_version)
                .execute(pool)
                .await?
                .rows_affected()
            });
            return Ok(if removed == 0 { NotSaved } else { Removed });
        }
        let Some((mut writer, id)) = self.lock_interaction(reader, target).await? else {
            return Ok(MissingPost);
        };
        if let FavoriteAction::Add {
            folder_id: Some(folder),
            ..
        } = action
            && folder != 0
            && writer.lock_folder(reader, folder, false).await?.is_none()
        {
            let saved: bool = with_tx!(writer, |tx| {
                sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM favorites WHERE post_id=$1 AND user_id=$2)",
                )
                .bind(id)
                .bind(reader.id)
                .fetch_one(tx)
                .await?
            });
            return Ok(if saved { Duplicate } else { MissingFolder });
        }
        let outcome = with_tx!(writer, |tx| {
            match action {
                FavoriteAction::Add { note, folder_id } => {
                    let added = sqlx::query(
                        "INSERT INTO favorites(post_id,user_id,created_at,note,folder_id)
                        VALUES($1,$2,$3,$4,$5) ON CONFLICT(post_id,user_id) DO NOTHING",
                    )
                    .bind(id)
                    .bind(reader.id)
                    .bind(history::timestamp(OffsetDateTime::now_utc())?)
                    .bind(note)
                    .bind(folder_id.filter(|&n| n != 0))
                    .execute(tx)
                    .await?
                    .rows_affected();
                    if added == 0 { Duplicate } else { Added }
                }
                FavoriteAction::Remove => {
                    let removed =
                        sqlx::query("DELETE FROM favorites WHERE post_id=$1 AND user_id=$2")
                            .bind(id)
                            .bind(reader.id)
                            .execute(tx)
                            .await?
                            .rows_affected();
                    if removed == 0 { NotSaved } else { Removed }
                }
            }
        });
        writer.commit().await?;
        Ok(outcome)
    }

    /// Return only this reader's record IDs, including their withdrawn posts
    /// as in the original check endpoint. No publication metadata is fetched.
    pub async fn favorite_ids(&self, reader: &User, ids: &[i64]) -> Result<BTreeMap<i64, i64>> {
        // One bound JSON array avoids driver-specific parameter limits.
        let requested = match self.0 {
            Backend::Sqlite(_) => "SELECT value FROM json_each($3)",
            Backend::Postgres(_) => "SELECT value::bigint FROM json_array_elements_text($3::json)",
        };
        let sql = format!(
            "SELECT f.post_id, f.id FROM favorites f JOIN users u ON u.id=f.user_id
            WHERE u.id=$1 AND u.session_version=$2 AND u.is_active AND NOT u.is_banned
            AND f.post_id IN ({requested})"
        );
        let rows: Vec<(i64, i64)> = with_pool!(self, |pool| {
            sqlx::query_as(&sql)
                .bind(reader.id)
                .bind(reader.session_version)
                .bind(serde_json::to_string(ids)?)
                .fetch_all(pool)
                .await?
        });
        Ok(rows.into_iter().collect())
    }

    /// Apply the same visibility cutoff to the page and its totals. Fetch only
    /// the selected posts' public fields, never private drafts or full bodies.
    pub async fn favorites(
        &self,
        reader: &User,
        page: i64,
        size: i64,
        folder_id: Option<i64>,
    ) -> Result<FavoritePage> {
        ensure!(
            page > 0 && (1..=100).contains(&size),
            "invalid favorites window"
        );
        let (_, published) = self.ranking_times();
        // Keep the indexed equality predicate out of an optional OR branch.
        let folder_id = folder_id.filter(|&n| n != 0);
        let filter = if folder_id.is_none() {
            ""
        } else {
            "AND f.folder_id=$5"
        };
        let sql = format!(
            "WITH visible AS (
                SELECT f.id,f.created_at,f.post_id {}
                JOIN favorites f ON f.post_id=b.id JOIN users u ON u.id=f.user_id
                WHERE u.id=$1 AND u.session_version=$2 AND u.is_active AND NOT u.is_banned
                AND {} {filter}
             ), selected AS (
                SELECT * FROM visible ORDER BY created_at DESC,id DESC LIMIT $3 OFFSET $4
             )
             SELECT totals.n,s.id,s.created_at,s.post_id,f.note,f.folder_id,b.slug AS post_slug,
                    b.generation,b.title,b.views,b.word_count,{published} AS published_at,
                    t.slug,t.name,t.name_en,t.name_ja,t.name_zh_hant
             FROM (SELECT COUNT(*) AS n FROM visible) totals
             LEFT JOIN selected s ON TRUE LEFT JOIN favorites f ON f.id=s.id
             LEFT JOIN posts b ON b.id=s.post_id
             LEFT JOIN post_terms a ON a.post_slug=b.slug AND a.kind='category'
             LEFT JOIN terms t ON t.kind=a.kind AND t.slug=a.term_slug
             ORDER BY s.created_at DESC,s.id DESC",
            self.article_source(),
            adjacent::VISIBLE
        );
        with_pool!(self, |pool| {
            let query = sqlx::query(&sql)
                .bind(reader.id)
                .bind(reader.session_version)
                .bind(size)
                .bind((page - 1).saturating_mul(size));
            let query = match folder_id {
                Some(id) => query.bind(id),
                None => query,
            };
            let rows = query.fetch_all(pool).await?;
            let mut total = 0;
            let mut items = Vec::with_capacity(rows.len());
            for row in rows {
                total = row.try_get("n")?;
                let Some(id) = row.try_get::<Option<i64>, _>("id")? else {
                    continue;
                };
                let category = row
                    .try_get::<Option<&str>, _>("slug")?
                    .map(|_| Term::from_row(&row))
                    .transpose()?;
                items.push(Favorite {
                    id,
                    created_at: row.try_get("created_at")?,
                    note: row.try_get("note")?,
                    folder_id: row.try_get("folder_id")?,
                    post_id: row.try_get("post_id")?,
                    slug: row.try_get("post_slug")?,
                    generation: row.try_get("generation")?,
                    title: row.try_get("title")?,
                    published_at: row.try_get("published_at")?,
                    views: row.try_get("views")?,
                    word_count: row.try_get("word_count")?,
                    category,
                });
            }
            Ok(FavoritePage {
                items,
                total,
                total_pages: total / size + i64::from(total % size != 0),
            })
        })
    }
}
