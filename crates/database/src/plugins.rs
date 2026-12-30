//! Metadata only. Neither the package nor a filesystem path is stored.
use super::{Backend, Database, Writer};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub type Settings = Map<String, Value>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub slug: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub settings_schema: Value,
    pub admin_menu: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Local,
    Upload,
    Remote,
}

impl Source {
    fn name(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Upload => "upload",
            Self::Remote => "remote",
        }
    }
}

#[derive(Debug)]
pub struct Plugin {
    pub id: i64,
    pub manifest: Manifest,
    pub source: Source,
    pub status: String,
    pub settings: Settings,
    pub installed_at: String,
    pub updated_at: String,
    pub activated_at: Option<String>,
}

#[derive(sqlx::FromRow)]
struct Row {
    id: i64,
    slug: String,
    manifest: String,
    source: String,
    status: String,
    settings: String,
    installed_at: String,
    updated_at: String,
    activated_at: Option<String>,
}

impl Row {
    fn decode(self) -> Result<Plugin> {
        let manifest: Manifest = serde_json::from_str(&self.manifest)?;
        ensure!(manifest.slug == self.slug, "inconsistent plugin record");
        let mut settings = serde_json::from_str(&self.settings)?;
        defaults(&manifest, &mut settings, false);
        Ok(Plugin {
            id: self.id,
            manifest,
            settings,
            status: self.status,
            installed_at: self.installed_at,
            updated_at: self.updated_at,
            activated_at: self.activated_at,
            source: match self.source.as_str() {
                "local" => Source::Local,
                "upload" => Source::Upload,
                "remote" => Source::Remote,
                _ => anyhow::bail!("invalid plugin source"),
            },
        })
    }
}

fn properties(manifest: &Manifest) -> Option<&Settings> {
    manifest
        .settings_schema
        .get("properties")?
        .as_object()
        .filter(|p| !p.is_empty())
}

fn defaults(manifest: &Manifest, settings: &mut Settings, replace: bool) {
    if let Some(props) = properties(manifest) {
        for (key, field) in props {
            if replace || field.get("default").is_some() {
                settings
                    .entry(key)
                    .or_insert_with(|| field["default"].clone());
            }
        }
    }
}

pub enum Change<'a> {
    Install(&'a Manifest, Source),
    Upgrade(Option<&'a Manifest>),
    Enable(bool),
    Delete,
    Configure { values: Settings, replace: bool },
}

#[derive(Debug)]
pub enum Outcome {
    Saved(Plugin),
    Unchanged(Plugin),
    Deleted,
    Missing,
    Active,
}

#[derive(Default, Serialize, Debug, PartialEq)]
pub struct Scan {
    pub added: usize,
    pub refreshed: usize,
}

const SELECT: &str = "SELECT id,slug,manifest,source,status,settings,installed_at,updated_at,activated_at FROM plugins";

impl Database {
    pub async fn plugins(&self) -> Result<Vec<Plugin>> {
        with_pool!(self, |pool| {
            sqlx::query_as::<_, Row>(SELECT)
                .fetch_all(pool)
                .await?
                .into_iter()
                .map(Row::decode)
                .collect()
        })
    }

    // Serialize catalog reconciliation with settings and lifecycle edits across processes.
    async fn plugin_writer(&self) -> Result<Writer<'_>> {
        let mut writer = self.interaction_writer().await?;
        if let super::writer::Connection::Pg(tx) = writer.connection() {
            sqlx::query("LOCK TABLE plugins IN SHARE ROW EXCLUSIVE MODE")
                .execute(&mut *tx)
                .await?;
        }
        Ok(writer)
    }

    pub async fn change_plugin(
        &self,
        actor: i64,
        slug: &str,
        op: Change<'_>,
        now: &str,
    ) -> Result<Outcome> {
        let mut writer = self.plugin_writer().await?;
        let result = writer.apply_plugin(actor, slug, op, now).await?;
        writer.commit().await?;
        Ok(result)
    }

    pub async fn scan_plugins(&self, actor: i64, local: &[Manifest], now: &str) -> Result<Scan> {
        let mut writer = self.plugin_writer().await?;
        let mut stats = Scan::default();
        for m in local {
            let current = writer.plugin(&m.slug).await?;
            let op = match current {
                None => {
                    stats.added += 1;
                    Change::Install(m, Source::Local)
                }
                Some(p) if p.manifest != *m => {
                    stats.refreshed += 1;
                    Change::Upgrade(Some(m))
                }
                _ => continue,
            };
            ensure!(
                matches!(
                    writer.apply_plugin(actor, &m.slug, op, now).await?,
                    Outcome::Saved(_)
                ),
                "unexpected scan result"
            );
        }
        let installed: Vec<String> = with_tx!(writer, |tx| {
            sqlx::query_scalar("SELECT slug FROM plugins WHERE source='local' AND status<>'active'")
                .fetch_all(&mut *tx)
                .await?
        });
        for slug in installed {
            if !local.iter().any(|m| m.slug == slug) {
                writer
                    .apply_plugin(actor, &slug, Change::Delete, now)
                    .await?;
            }
        }
        writer.commit().await?;
        Ok(stats)
    }
}

impl Writer<'_> {
    async fn plugin(&mut self, slug: &str) -> Result<Option<Plugin>> {
        let sql = format!("{SELECT} WHERE slug=$1");
        with_tx!(self, |tx| {
            sqlx::query_as::<_, Row>(&sql)
                .bind(slug)
                .fetch_optional(&mut *tx)
                .await?
                .map(Row::decode)
                .transpose()
        })
    }

    async fn apply_plugin(
        &mut self,
        actor: i64,
        slug: &str,
        op: Change<'_>,
        now: &str,
    ) -> Result<Outcome> {
        let current = self.plugin(slug).await?;
        let action = match op {
            Change::Install(m, source) => {
                ensure!(m.slug == slug, "package slug mismatch");
                if current.is_some_and(|p| p.status == "active") {
                    return Ok(Outcome::Active);
                }
                with_tx!(self, |tx| {
                    sqlx::query("INSERT INTO plugins(slug,manifest,source,status,installed_at,updated_at)
                        VALUES($1,$2,$3,'installed',$4,$4)
                        ON CONFLICT(slug) DO UPDATE SET manifest=$2,source=$3,updated_at=$4,
                        status=CASE WHEN plugins.status='error' THEN 'installed' ELSE plugins.status END")
                        .bind(slug).bind(serde_json::to_string(m)?).bind(source.name()).bind(now)
                        .execute(&mut *tx).await?;
                });
                source.name()
            }
            _ if current.is_none() => return Ok(Outcome::Missing),
            Change::Delete => {
                if current.is_some_and(|p| p.status == "active") {
                    return Ok(Outcome::Active);
                }
                with_tx!(self, |tx| {
                    sqlx::query("DELETE FROM plugins WHERE slug=$1")
                        .bind(slug)
                        .execute(&mut *tx)
                        .await?;
                });
                "delete"
            }
            Change::Upgrade(manifest) => {
                let Some(m) = manifest else {
                    return Ok(Outcome::Missing);
                };
                ensure!(m.slug == slug, "manifest slug mismatch");
                with_tx!(self, |tx| {
                    sqlx::query("UPDATE plugins SET manifest=$1,updated_at=$2,
                        status=CASE WHEN status='error' THEN 'installed' ELSE status END WHERE slug=$3")
                        .bind(serde_json::to_string(m)?).bind(now).bind(slug).execute(&mut *tx).await?;
                });
                "upgrade"
            }
            Change::Enable(enabled) => {
                let Some(p) = current else {
                    return Ok(Outcome::Missing);
                };
                if (p.status == "active") == enabled {
                    return Ok(Outcome::Unchanged(p));
                }
                with_tx!(self, |tx| {
                    sqlx::query("UPDATE plugins SET status=$1,updated_at=$2,
                        activated_at=CASE WHEN $1='active' THEN $2 ELSE activated_at END WHERE slug=$3")
                        .bind(if enabled{"active"}else{"inactive"}).bind(now).bind(slug).execute(&mut *tx).await?;
                });
                if enabled { "activate" } else { "deactivate" }
            }
            Change::Configure { values, replace } => {
                let Some(p) = current else {
                    return Ok(Outcome::Missing);
                };
                let mut settings = p.settings;
                if replace && properties(&p.manifest).is_some() {
                    settings.clear();
                    defaults(&p.manifest, &mut settings, true);
                }
                let props = properties(&p.manifest);
                settings.extend(
                    values
                        .into_iter()
                        .filter(|(k, _)| props.is_none_or(|keys| keys.contains_key(k))),
                );
                with_tx!(self, |tx| {
                    sqlx::query("UPDATE plugins SET settings=$1,updated_at=$2 WHERE slug=$3")
                        .bind(serde_json::to_string(&settings)?)
                        .bind(now)
                        .bind(slug)
                        .execute(&mut *tx)
                        .await?;
                });
                if replace { "replace" } else { "patch" }
            }
        };
        with_tx!(self, |tx| {
            sqlx::query(
                "INSERT INTO plugin_audit(actor_id,slug,action,created_at) VALUES($1,$2,$3,$4)",
            )
            .bind(actor)
            .bind(slug)
            .bind(action)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        });
        Ok(match self.plugin(slug).await? {
            Some(p) => Outcome::Saved(p),
            None => Outcome::Deleted,
        })
    }
}
