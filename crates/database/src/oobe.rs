//! Process-local setup draft. Only fields safe to show to another anonymous
//! visitor belong here. The existing singleton site row is the durable latch.
use super::{Backend, Database, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

mod journal;
pub use journal::{Frame, Journal, Progress};

impl Database {
    /// Read the committed latch, including changes from another service instance.
    pub async fn oobe_complete(&self) -> Result<bool> {
        with_pool!(self, |pool| {
            Ok(
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM site WHERE id = 1)")
                    .fetch_one(pool)
                    .await?,
            )
        })
    }
}

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    #[default]
    Sqlite,
    Postgresql,
}

#[derive(Default, Serialize)]
pub struct Storage {
    pub db_type: Engine,
    pub db_port: u16,
    pub redis_enabled: bool,
}

#[derive(Serialize)]
pub struct Site {
    pub site_name: String,
    pub site_url: String,
    pub enable_comments: bool,
    pub enable_registration: bool,
    pub enable_rss: bool,
}

#[derive(Serialize)]
pub struct Admin {
    pub username: String,
    pub nickname: String,
}

#[derive(Default)]
pub struct Draft {
    pub production: bool,
    pub storage: Option<Storage>,
    pub site: Option<Site>,
    pub admin: Option<Admin>,
}

impl Draft {
    pub fn snapshot(&self) -> Value {
        fn section<T: Serialize>(item: Option<&T>) -> Value {
            item.map_or_else(|| json!({}), |item| json!(item))
        }
        json!({
            "current_step": if self.admin.is_some() {5} else if self.site.is_some() {4}
                else if self.storage.is_some() {3} else {1},
            "total_steps": 5,
            "environment": if self.production {"production"} else {"development"},
            "database_config":section(self.storage.as_ref()),
            "site_config":section(self.site.as_ref()),
            "admin_config":section(self.admin.as_ref()),
            "completed":false,"errors":[]
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn oobe_latch_ignores_rolled_back_marker() -> Result<()> {
        let db = Database::connect("sqlite::memory:").await?;
        let Backend::Sqlite(pool) = &db.0 else {
            unreachable!()
        };
        let marker = "INSERT INTO site (id, name) VALUES (1, 'fixture')";
        let mut txn = pool.begin().await?;
        sqlx::query(marker).execute(&mut *txn).await?;
        txn.rollback().await?;
        assert!(!db.oobe_complete().await?);
        sqlx::query(marker).execute(pool).await?;
        assert!(db.oobe_complete().await?);
        assert!(sqlx::query(marker).execute(pool).await.is_err());
        assert!(db.oobe_complete().await?);
        Ok(())
    }
}
