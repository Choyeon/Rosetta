//! Account projections deliberately exclude credentials. The role is the only
//! persisted source of privilege, including for pre-v8 installations.
use super::{Backend, Database, ProfileImage};
use anyhow::{Result, ensure};
use serde::Serialize;
use sqlx::{FromRow, Row};

mod directory;
mod register;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "TEXT", rename_all = "snake_case")]
pub enum Role {
    Subscriber,
    Contributor,
    Author,
    Editor,
    Admin,
    SuperAdmin,
}

impl Role {
    pub const ASSIGNABLE: [Self; 5] = [
        Self::Subscriber,
        Self::Contributor,
        Self::Author,
        Self::Editor,
        Self::Admin,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Subscriber => "subscriber",
            Self::Contributor => "contributor",
            Self::Author => "author",
            Self::Editor => "editor",
            Self::Admin => "admin",
            Self::SuperAdmin => "super_admin",
        }
    }

    pub fn staff(self) -> bool {
        matches!(self, Self::Admin | Self::SuperAdmin)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub role: Role,
    pub is_active: bool,
    pub is_banned: bool,
    pub version: i64,
    #[serde(skip)]
    pub session_version: i64,
    pub nickname: Option<String>,
    pub email: Option<String>,
}

impl User {
    pub fn enabled(&self) -> bool {
        self.is_active && !self.is_banned
    }
}

const FIELDS: &str =
    "id, username, role, is_active, is_banned, version, session_version, nickname, email";
const DETAILS: &str = "bio, website, github, qq, avatar, cover_image, avatar_source, title_id";

/// Private fields are only read for the account holder and owner detail views.
#[derive(Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct UserProfile {
    #[sqlx(flatten)]
    pub user: User,
    pub bio: Option<String>,
    pub website: Option<String>,
    pub github: Option<String>,
    pub qq: Option<String>,
    pub avatar: Option<String>,
    pub cover_image: Option<String>,
    pub avatar_source: String,
    /// Read-only here. Only the assignment transaction changes this relation.
    pub title_id: Option<i64>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ProfileConflict {
    Stale,
    Avatar,
    Cover,
    Username,
    Email,
}

/// Absent flags are unrestricted. Staff includes the owner.
#[derive(Default)]
pub struct UserFilter<'a> {
    pub search: &'a str,
    pub role: Option<Role>,
    pub is_staff: Option<bool>,
    pub is_superuser: Option<bool>,
    pub is_active: Option<bool>,
    pub is_banned: Option<bool>,
}

impl Database {
    pub(super) fn joined_at_sql(&self) -> &'static str {
        match self.0 {
            Backend::Sqlite(_) => "strftime('%Y-%m-%dT%H:%M:%SZ','now')",
            Backend::Postgres(_) => {
                r#"to_char(CURRENT_TIMESTAMP AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS"Z"')"#
            }
        }
    }

    pub async fn user(&self, id: i64) -> Result<Option<User>> {
        with_pool!(self, |pool| {
            Ok(
                sqlx::query_as(&format!("SELECT {FIELDS} FROM users WHERE id=$1"))
                    .bind(id)
                    .fetch_optional(pool)
                    .await?,
            )
        })
    }

    pub async fn user_profile(&self, id: i64) -> Result<Option<UserProfile>> {
        with_pool!(self, |pool| {
            Ok(
                sqlx::query_as(&format!("SELECT {FIELDS},{DETAILS} FROM users WHERE id=$1"))
                    .bind(id)
                    .fetch_optional(pool)
                    .await?,
            )
        })
    }

    /// Apply an authorized, merged profile and any access changes atomically.
    /// All edits invalidate old forms. Only access changes invalidate sessions.
    pub async fn save_profile(
        &self,
        p: &UserProfile,
    ) -> Result<Result<UserProfile, ProfileConflict>> {
        let u = &p.user;
        // Keep legacy strings opaque when editing unrelated fields. The
        // conditional UPDATE below pins this snapshot across connections.
        let Some(before) = self
            .user_profile(u.id)
            .await?
            .filter(|b| b.user.version == u.version)
        else {
            return Ok(Err(ProfileConflict::Stale));
        };
        let sql = format!(
            "UPDATE users SET username=$1, nickname=$2, email=$3, bio=$4, website=$5, github=$6,
             qq=$7, avatar=$8, cover_image=$9, avatar_source=$10,
             session_version=session_version+CASE WHEN role<>$11 OR is_active<>$12 OR is_banned<>$13
                 THEN 1 ELSE 0 END,
             role=$11, is_active=$12, is_banned=$13, version=version+1
             WHERE id=$14 AND version=$15 AND (
                 (id<>1 AND role<>'super_admin' AND $11<>'super_admin')
                 OR (role=$11 AND is_active=$12 AND is_banned=$13))
             RETURNING {FIELDS},{DETAILS}"
        );
        let mut writer = self.writer().await?;
        let saved = with_tx!(writer, |tx| {
            let result = sqlx::query_as::<_, UserProfile>(&sql)
                .bind(&u.username)
                .bind(&u.nickname)
                .bind(&u.email)
                .bind(&p.bio)
                .bind(&p.website)
                .bind(&p.github)
                .bind(&p.qq)
                .bind(&p.avatar)
                .bind(&p.cover_image)
                .bind(&p.avatar_source)
                .bind(u.role.key())
                .bind(u.is_active)
                .bind(u.is_banned)
                .bind(u.id)
                .bind(u.version)
                .fetch_optional(&mut *tx)
                .await;
            match result {
                Ok(Some(row)) => row,
                Ok(None) => return Ok(Err(ProfileConflict::Stale)),
                Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
                    // PostgreSQL supplies the constraint name, SQLite the column.
                    let conflict = match (e.constraint(), e.message()) {
                        (Some("users_email_unique"), _)
                        | (_, "UNIQUE constraint failed: users.email") => ProfileConflict::Email,
                        (Some("users_username_key"), _)
                        | (_, "UNIQUE constraint failed: users.username") => {
                            ProfileConflict::Username
                        }
                        _ => return Err(sqlx::Error::Database(e).into()),
                    };
                    return Ok(Err(conflict));
                }
                Err(e) => return Err(e.into()),
            }
        });
        if before.avatar != p.avatar
            && !writer
                .sync_image(ProfileImage::Avatar, u.id, p.avatar.as_deref())
                .await?
        {
            return Ok(Err(ProfileConflict::Avatar));
        }
        if before.cover_image != p.cover_image
            && !writer
                .sync_image(ProfileImage::Cover, u.id, p.cover_image.as_deref())
                .await?
        {
            return Ok(Err(ProfileConflict::Cover));
        }
        writer.commit().await?;
        Ok(Ok(saved))
    }

    /// Count and slice one snapshot, including the total when the page is empty.
    pub async fn user_directory(
        &self,
        filter: UserFilter<'_>,
        limit: i64,
        offset: i64,
    ) -> Result<(Vec<User>, i64)> {
        ensure!(limit > 0 && offset >= 0, "invalid user window");
        // Match SQLite's ASCII case folding on PostgreSQL regardless of its locale.
        // Substring functions treat %, _ and backslashes as literal input.
        let search = ["username", "nickname", "email", "qq", "github"]
            .map(|column| match self.0 {
                Backend::Sqlite(_) => format!("instr(lower({column}),$1) > 0"),
                Backend::Postgres(_) => format!(r#"strpos(lower({column} COLLATE "C"),$1) > 0"#),
            })
            .join(" OR ");
        let sql = format!(
            "WITH matched AS (
                SELECT {FIELDS} FROM users
                WHERE ({search})
                  AND COALESCE(role = $2, TRUE)
                  AND COALESCE((role IN ('admin','super_admin')) = $3, TRUE)
                  AND COALESCE((role = 'super_admin') = $4, TRUE)
                  AND COALESCE(is_active = $5, TRUE)
                  AND COALESCE(is_banned = $6, TRUE)
             )
             SELECT counts.total, page.* FROM (SELECT COUNT(*) AS total FROM matched) counts
             LEFT JOIN (SELECT * FROM matched ORDER BY id DESC LIMIT $7 OFFSET $8) page ON TRUE
             ORDER BY page.id DESC"
        );
        with_pool!(self, |pool| {
            let rows = sqlx::query(&sql)
                .bind(filter.search.to_ascii_lowercase())
                .bind(filter.role.map(Role::key))
                .bind(filter.is_staff)
                .bind(filter.is_superuser)
                .bind(filter.is_active)
                .bind(filter.is_banned)
                .bind(limit)
                .bind(offset)
                .fetch_all(pool)
                .await?;
            let mut items = Vec::with_capacity(rows.len());
            let mut total = 0;
            for row in &rows {
                total = row.try_get("total")?;
                if row.try_get::<Option<i64>, _>("id")?.is_some() {
                    items.push(User::from_row(row)?);
                }
            }
            Ok((items, total))
        })
    }

    /// The version must still match when issuing a session after Argon2 verification.
    pub async fn credentials(&self, username: &str) -> Result<Option<(i64, i64, String)>> {
        with_pool!(self, |pool| {
            Ok(
                sqlx::query_as("SELECT id,version,password_hash FROM users WHERE username=$1")
                    .bind(username)
                    .fetch_optional(pool)
                    .await?,
            )
        })
    }

    /// User rows are never removed. Allocate under the single-process write lock.
    pub async fn create_user(
        &self,
        username: &str,
        hash: &str,
        role: Role,
        active: bool,
    ) -> Result<Option<User>> {
        ensure!(
            role != Role::SuperAdmin && !hash.is_empty(),
            "invalid account"
        );
        with_pool!(self, |pool| {
            Ok(sqlx::query_as(&format!(
                "INSERT INTO users (id,username,password_hash,role,is_active,created_at)
                 VALUES ((SELECT MAX(id)+1 FROM users),$1,$2,$3,$4,{})
                 ON CONFLICT (username) DO NOTHING RETURNING {FIELDS}",
                self.joined_at_sql()
            ))
            .bind(username)
            .bind(hash)
            .bind(role.key())
            .bind(active)
            .fetch_optional(pool)
            .await?)
        })
    }

    /// Revoke prior sessions with the same commit as a role or status change.
    pub async fn change_access(&self, user: &User) -> Result<Option<User>> {
        ensure!(user.role != Role::SuperAdmin, "invalid role");
        with_pool!(self, |pool| {
            Ok(sqlx::query_as(&format!(
                "UPDATE users SET role=$1,is_active=$2,is_banned=$3,version=version+1,session_version=session_version+1
                 WHERE id=$4 AND version=$5 AND id <> 1 AND role <> 'super_admin' RETURNING {FIELDS}"
            ))
            .bind(user.role.key())
            .bind(user.is_active)
            .bind(user.is_banned)
            .bind(user.id)
            .bind(user.version)
            .fetch_optional(pool)
            .await?)
        })
    }

    pub async fn change_password(&self, user: &User, hash: &str) -> Result<bool> {
        self.write_password(user, hash, true).await
    }

    /// Administrative resets can never target the installer or a super administrator.
    pub async fn reset_password(&self, user: &User, hash: &str) -> Result<bool> {
        self.write_password(user, hash, false).await
    }

    async fn write_password(&self, user: &User, hash: &str, self_service: bool) -> Result<bool> {
        ensure!(!hash.is_empty(), "empty password hash");
        with_pool!(self, |pool| {
            Ok(sqlx::query(
                "UPDATE users SET password_hash=$1,version=version+1,session_version=session_version+1 WHERE id=$2 AND version=$3
                 AND ($4 OR (id <> 1 AND role <> 'super_admin'))",
            )
            .bind(hash)
            .bind(user.id)
            .bind(user.version)
            .bind(self_service)
            .execute(pool)
            .await?
            .rows_affected()
                == 1)
        })
    }

    pub async fn article_author(&self, slug: &str) -> Result<Option<i64>> {
        with_pool!(self, |pool| {
            Ok(sqlx::query_scalar(
                "SELECT author_id FROM posts WHERE slug=$1
                 UNION ALL SELECT author_id FROM post_drafts WHERE slug=$1 LIMIT 1",
            )
            .bind(slug)
            .fetch_optional(pool)
            .await?)
        })
    }
}
