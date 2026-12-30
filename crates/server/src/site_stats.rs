use super::*;
use rosetta_database::SiteStats;

impl Service {
    pub(super) async fn site_stats(&self) -> Result<SiteStats> {
        let revision = self.public_clock.snapshot().await.map(|s| s.revision);
        self.stats_for(revision).await
    }

    pub(super) async fn stats_for(
        &self,
        revision: Option<rosetta_database::PublicRevision>,
    ) -> Result<SiteStats> {
        if revision.is_none() && self.public_clock.enabled() {
            return Ok(self.db.site_stats().await?);
        }
        let generation = self.generation.load(Ordering::Acquire);
        self.site_stats
            .try_get_with((generation, revision), async {
                self.db.site_stats().await.map_err(Failure::from)
            })
            .await
            .map_err(|err| *err)
    }
}

pub(super) async fn legacy(State(s): State<App>) -> Result<Json<SiteStats>> {
    Ok(Json(s.site_stats().await?))
}

pub(super) async fn fetch(State(s): State<App>) -> Result<Json<Success<SiteStats>>> {
    Ok(ok(s.site_stats().await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn generation_change_prevents_stale_totals_after_a_racing_fill() -> anyhow::Result<()> {
        let db = Database::connect("sqlite::memory:").await?;
        db.install("Blog", "owner", "fixture").await?;
        let s = Service::new(
            db,
            String::new(),
            OnceLock::from("Blog".to_owned()),
            tokio::sync::broadcast::channel(1).0,
        );
        let old = s.site_stats().await.unwrap();
        s.db.publish("live", "Live", "Body").await?;
        assert_eq!(s.site_stats().await.unwrap(), old);
        s.changed();
        s.site_stats.insert((0, None), old).await;
        assert_eq!(s.site_stats().await.unwrap().total_posts, 1);
        Ok(())
    }
}
