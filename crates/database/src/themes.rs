//! One small, transactionally edited inventory per installation. No asset bytes or paths.
use super::{Backend, Database};
use anyhow::{Result, ensure};

pub const LIMIT: usize = 64;
const READ: &str = "SELECT id,slug,manifest,source,mods,active_slot,installed_at,updated_at,activated_at FROM themes ORDER BY id LIMIT 65";

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct Theme {
    pub id: i64,
    pub slug: String,
    pub manifest: String,
    pub source: String,
    pub mods: String,
    pub active_slot: Option<i64>,
    pub installed_at: String,
    pub updated_at: String,
    pub activated_at: Option<String>,
}

impl Database {
    pub async fn themes(&self) -> Result<Vec<Theme>> {
        with_pool!(self, |pool| {
            let rows = sqlx::query_as(READ).fetch_all(pool).await?;
            ensure!(rows.len() <= LIMIT, "invalid theme inventory size");
            Ok(rows)
        })
    }

    /// Validate against the locked snapshot before changing anything. The callback may
    /// reject an entire scan, including changes to previously visited themes.
    pub async fn edit_themes<T, E>(
        &self,
        actor: i64,
        action: &str,
        now: &str,
        edit: impl FnOnce(&mut Vec<Theme>) -> std::result::Result<T, E>,
    ) -> Result<std::result::Result<(T, Vec<Theme>), E>> {
        let mut writer = self.interaction_writer().await?;
        if let super::writer::Connection::Pg(conn) = writer.connection() {
            sqlx::query("LOCK TABLE themes IN SHARE ROW EXCLUSIVE MODE")
                .execute(conn)
                .await?;
        }
        let mut rows: Vec<Theme> =
            with_tx!(writer, |tx| { sqlx::query_as(READ).fetch_all(tx).await? });
        ensure!(rows.len() <= LIMIT, "invalid theme inventory size");
        let before = rows.clone();
        let outcome = match edit(&mut rows) {
            Ok(value) => value,
            Err(err) => return Ok(Err(err)),
        };
        ensure!(rows.len() <= LIMIT, "theme limit exceeded");
        let mut changed = Vec::new();
        for old in &before {
            if !rows.iter().any(|r| r.id == old.id) {
                with_tx!(writer, |tx| {
                    sqlx::query("DELETE FROM themes WHERE id=$1")
                        .bind(old.id)
                        .execute(tx)
                        .await?;
                });
                changed.push(old.slug.clone());
            }
        }
        // Release the old slot first, even if the new active theme has a lower id.
        rows.sort_by_key(|r| r.active_slot);
        for row in &mut rows {
            if before.contains(row) {
                continue;
            }
            ensure!(
                row.manifest.len() <= 16384 && row.mods.len() <= 8192,
                "theme record too large"
            );
            if row.id != 0 {
                ensure!(
                    before.iter().any(|r| r.id == row.id && r.slug == row.slug),
                    "invalid theme identity"
                );
            }
            row.updated_at = now.to_owned();
            with_tx!(writer, |tx| {
                if row.id == 0 {
                    row.id = sqlx::query_scalar(
                        "INSERT INTO themes (slug,manifest,source,mods,active_slot,installed_at,updated_at,activated_at)
                        VALUES ($1,$2,$3,$4,$5,$6,$6,$7) RETURNING id"
                    ).bind(&row.slug).bind(&row.manifest).bind(&row.source).bind(&row.mods)
                        .bind(row.active_slot).bind(now).bind(&row.activated_at).fetch_one(tx).await?;
                    row.installed_at = now.to_owned();
                } else {
                    sqlx::query("UPDATE themes SET manifest=$1,source=$2,mods=$3,active_slot=$4,updated_at=$5,activated_at=$6 WHERE id=$7")
                        .bind(&row.manifest).bind(&row.source).bind(&row.mods).bind(row.active_slot)
                        .bind(now).bind(&row.activated_at).bind(row.id).execute(tx).await?;
                }
            });
            changed.push(row.slug.clone());
        }
        for slug in changed {
            with_tx!(writer, |tx| {
                sqlx::query("INSERT INTO theme_audit (actor_id,slug,action,created_at) VALUES ($1,$2,$3,$4)")
                    .bind(actor).bind(&slug).bind(action).bind(now).execute(tx).await?;
            });
        }
        writer.commit().await?;
        Ok(Ok((outcome, rows)))
    }
}
