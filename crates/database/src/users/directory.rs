//! Staff lookup is narrower than the administration directory. Contact fields
//! must never cross the database boundary here, even for the site owner.
use super::{Backend, Database, Role};
use crate::{TitleBadge, is_local_avatar, profile_images::ACTIVE_AVATAR, titles::BadgeRow};
use anyhow::{Result, ensure};
use serde::Serialize;
use sqlx::{FromRow, Row};

#[derive(Serialize, FromRow)]
pub struct UserListItem {
    id: i64,
    username: String,
    nickname: Option<String>,
    role: Role,
    is_active: bool,
    created_at: Option<String>,
    avatar: Option<String>,
    #[sqlx(skip)]
    resolved_avatar_url: Option<String>,
    #[sqlx(skip)]
    title: Option<TitleBadge>,
}

impl Database {
    pub async fn staff_directory(
        &self,
        search: &str,
        sort: &str,
        descending: bool,
        limit: i64,
        offset: i64,
    ) -> Result<(Vec<UserListItem>, i64)> {
        ensure!(limit > 0 && offset >= 0, "invalid user window");
        // Only fixed SQL fragments enter ORDER BY. This schema has no last_login,
        // so that key follows the same creation-time fallback as unknown keys.
        let column = match sort {
            "username" => "username",
            _ => "created_at",
        };
        let direction = if descending { "DESC" } else { "ASC" };
        let sql = format!(
            "WITH matched AS (
                SELECT id,username,created_at FROM users
                WHERE lower(username) LIKE lower($1) OR lower(nickname) LIKE lower($1)
                   OR lower(email) LIKE lower($1)
             )
             SELECT totals.total,u.id,u.username,u.nickname,u.role,u.is_active,u.created_at,
                    a.url AS avatar,t.id AS badge_id,t.name,t.color,t.icon,t.description
             FROM (SELECT COUNT(*) AS total FROM matched) totals
             LEFT JOIN (SELECT * FROM matched ORDER BY {column} {direction} NULLS LAST,id {direction}
                        LIMIT $2 OFFSET $3) page ON TRUE
             LEFT JOIN users u ON u.id=page.id
             LEFT JOIN user_avatars a ON {ACTIVE_AVATAR}
             LEFT JOIN user_titles t ON t.id=u.title_id
             ORDER BY page.{column} {direction} NULLS LAST,page.id {direction}"
        );
        with_pool!(self, |pool| {
            let rows = sqlx::query(&sql)
                .bind(format!("%{search}%"))
                .bind(limit)
                .bind(offset)
                .fetch_all(pool)
                .await?;
            let mut items = Vec::with_capacity(rows.len());
            let mut total = 0;
            for row in &rows {
                total = row.try_get("total")?;
                if row.try_get::<Option<i64>, _>("id")?.is_some() {
                    let mut item = UserListItem::from_row(row)?;
                    item.avatar = item.avatar.filter(|url| is_local_avatar(url));
                    item.resolved_avatar_url.clone_from(&item.avatar);
                    if row.try_get::<Option<i64>, _>("badge_id")?.is_some() {
                        item.title = Some(BadgeRow::from_row(row)?.decode()?);
                    }
                    items.push(item);
                }
            }
            Ok((items, total))
        })
    }
}
