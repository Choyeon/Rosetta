//! Only the route selects the image kind. Neither a filename nor a submitted
//! field can select a table or cause a write to the other kind of image.
use super::{Backend, Database, User, Writer};
use anyhow::{Result, ensure};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileImage {
    Avatar,
    Cover,
}

impl ProfileImage {
    fn table(self) -> &'static str {
        match self {
            Self::Avatar => "user_avatars",
            Self::Cover => "user_covers",
        }
    }

    pub fn directory(self) -> &'static str {
        match self {
            Self::Avatar => "/media/avatars/",
            Self::Cover => "/media/covers/",
        }
    }

    pub fn path(self, key: u128) -> String {
        format!("{}r3-{key:032x}.jpg", self.directory())
    }

    fn reserved(self, path: &str) -> bool {
        path.strip_prefix(self.directory())
            .is_some_and(|s| s.starts_with("r3-"))
    }

    pub fn matches(self, path: &str) -> bool {
        path.strip_prefix(self.directory())
            .and_then(|s| s.strip_prefix("r3-"))
            .and_then(|s| s.strip_suffix(".jpg"))
            .is_some_and(|s| {
                s.len() == 32
                    && s.bytes()
                        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
            })
    }
}

// Same predicates for SSR, JSON, account previews and byte delivery.
pub(super) const ACTIVE_AVATAR: &str =
    "a.user_id=u.id AND NOT a.pending AND a.url=u.avatar AND u.avatar_source IN ('auto','custom')";
pub(super) const ACTIVE_COVER: &str = "c.user_id=u.id AND NOT c.pending AND c.url=u.cover_image";

#[derive(Default, sqlx::FromRow)]
pub struct SavedImages {
    pub avatar: Option<String>,
    pub cover: Option<String>,
}

impl Database {
    /// Account settings must not load raw legacy addresses, even local-looking ones.
    pub async fn saved_images(&self, id: i64) -> Result<SavedImages> {
        let sql = format!(
            "SELECT a.url AS avatar, c.url AS cover FROM users u
            LEFT JOIN user_avatars a ON {ACTIVE_AVATAR}
            LEFT JOIN user_covers c ON {ACTIVE_COVER} WHERE u.id=$1"
        );
        with_pool!(self, |pool| {
            Ok(sqlx::query_as(&sql).bind(id).fetch_one(pool).await?)
        })
    }

    /// A stale tab cannot discard a newer upload or a published image.
    pub async fn discard_image(&self, kind: ProfileImage, id: i64, url: &str) -> Result<bool> {
        if !kind.matches(url) {
            return Ok(false);
        }
        let sql = format!(
            "DELETE FROM {} WHERE user_id=$1 AND pending AND url=$2",
            kind.table()
        );
        with_pool!(self, |pool| {
            Ok(sqlx::query(&sql)
                .bind(id)
                .bind(url)
                .execute(pool)
                .await?
                .rows_affected()
                == 1)
        })
    }

    pub async fn stage_image(
        &self,
        kind: ProfileImage,
        user: &User,
        url: &str,
        jpeg: &[u8],
    ) -> Result<bool> {
        ensure!(kind.matches(url), "invalid local image path");
        let sql = format!(
            "INSERT INTO {}(user_id,pending,url,jpeg)
                 SELECT id,TRUE,$2,$3 FROM users
                 WHERE id=$1 AND session_version=$4 AND is_active AND NOT is_banned
                 ON CONFLICT(user_id,pending) DO UPDATE SET url=excluded.url,jpeg=excluded.jpeg",
            kind.table()
        );
        with_pool!(self, |pool| {
            let result = sqlx::query(&sql)
                .bind(user.id)
                .bind(url)
                .bind(jpeg)
                .bind(user.session_version)
                .execute(pool)
                .await?;
            Ok(result.rows_affected() == 1)
        })
    }

    /// Authorize and load in one snapshot, including for bookmarked URLs.
    pub async fn profile_image(
        &self,
        kind: ProfileImage,
        url: &str,
        viewer: Option<&User>,
    ) -> Result<Option<Vec<u8>>> {
        if !kind.matches(url) {
            return Ok(None);
        }
        let viewer = viewer.filter(|v| v.enabled());
        let (alias, active) = match kind {
            ProfileImage::Avatar => ("a", ACTIVE_AVATAR),
            ProfileImage::Cover => ("c", ACTIVE_COVER),
        };
        let table = kind.table();
        let sql = format!(
            "SELECT {alias}.jpeg FROM {table} {alias} JOIN users u ON u.id={alias}.user_id
             LEFT JOIN user_preferences p ON p.user_id=u.id
             WHERE {alias}.url=$1 AND (
               ({alias}.pending AND u.id=$2 AND u.is_active AND NOT u.is_banned)
               OR ({active} AND (u.id=$2 OR $3 OR (u.is_active AND NOT u.is_banned
                     AND COALESCE(p.public_profile,TRUE)))))"
        );
        with_pool!(self, |pool| {
            Ok(sqlx::query_scalar(&sql)
                .bind(url)
                .bind(viewer.map(|v| v.id))
                .bind(viewer.is_some_and(|v| v.role.staff()))
                .fetch_optional(pool)
                .await?)
        })
    }
}

impl Writer<'_> {
    /// Only changed fields enter this function. A failed claim rolls back the
    /// entire edit, including any earlier claim of the other kind.
    pub(super) async fn sync_image(
        &mut self,
        kind: ProfileImage,
        id: i64,
        path: Option<&str>,
    ) -> Result<bool> {
        let table = kind.table();
        let local =
            path.filter(|s| ProfileImage::Avatar.reserved(s) || ProfileImage::Cover.reserved(s));
        if local.is_some_and(|s| !kind.matches(s)) {
            return Ok(false);
        }
        let delete = format!("DELETE FROM {table} WHERE user_id=$1 AND NOT pending");
        let claim =
            format!("UPDATE {table} SET pending=FALSE WHERE user_id=$1 AND url=$2 AND pending");
        with_tx!(self, |tx| {
            sqlx::query(&delete).bind(id).execute(&mut *tx).await?;
            let Some(url) = local else {
                return Ok(true);
            };
            Ok(sqlx::query(&claim)
                .bind(id)
                .bind(url)
                .execute(&mut *tx)
                .await?
                .rows_affected()
                == 1)
        })
    }
}
