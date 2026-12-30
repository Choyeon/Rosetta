//! File SQLite only. One connection observes external commits and writes
//! article counters. Its own commits do not advance PRAGMA data_version.

use super::{Backend, Database, adjacent};
use anyhow::Result;
use sqlx::{Connection, QueryBuilder, SqliteConnection};
use std::{collections::HashMap, sync::Arc};
use tokio::sync::{OnceCell, mpsc, oneshot};

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
pub struct PublicRevision(u64);

#[derive(Clone)]
pub struct PublicSnapshot {
    pub revision: PublicRevision,
    pub second: i64,
    // Absolute counts, never increments. A cache fill might already have
    // observed a later commit than the probe which started that fill.
    views: Arc<HashMap<i64, i64>>,
}

impl PublicSnapshot {
    pub(super) fn changed_ids(&self) -> impl Iterator<Item = &i64> {
        self.views.keys()
    }

    pub fn views(&self, id: i64, original: i64) -> i64 {
        self.views
            .get(&id)
            .copied()
            .map_or(original, |n| n.max(original))
    }
}

enum Request {
    Probe(oneshot::Sender<Option<PublicSnapshot>>),
    View(String, i64, oneshot::Sender<bool>),
}

pub struct PublicReadClock {
    db: Database,
    sender: OnceCell<mpsc::Sender<Request>>,
}

impl Database {
    pub fn public_read_clock(&self) -> PublicReadClock {
        PublicReadClock {
            db: self.clone(),
            sender: OnceCell::new(),
        }
    }
}

impl PublicReadClock {
    pub fn enabled(&self) -> bool {
        matches!(&self.db.0, Backend::Sqlite(pool) if pool.options().get_max_connections() > 1)
    }

    async fn sender(&self) -> Option<&mpsc::Sender<Request>> {
        let Backend::Sqlite(pool) = &self.db.0 else {
            return None;
        };
        if !self.enabled() {
            return None;
        }
        // Publish the queue only after the connection opens. If opening fails,
        // requests can still read and record views through the normal pool.
        self.sender
            .get_or_try_init(|| async {
                let conn = SqliteConnection::connect_with(&pool.connect_options()).await?;
                let (tx, rx) = mpsc::channel(256);
                tokio::spawn(serve(conn, rx));
                Ok::<_, sqlx::Error>(tx)
            })
            .await
            .ok()
    }

    pub async fn snapshot(&self) -> Option<PublicSnapshot> {
        let tx = self.sender().await?;
        let (send, reply) = oneshot::channel();
        tx.send(Request::Probe(send)).await.ok()?;
        reply.await.ok().flatten()
    }

    /// A closed queue before submission permits a direct write. Never
    /// replay an accepted write on a lost acknowledgement.
    pub async fn record_view(&self, slug: &str, generation: i64) -> Result<()> {
        if let Some(tx) = self.sender().await
            && let Ok(permit) = tx.reserve().await
        {
            let (send, reply) = oneshot::channel();
            permit.send(Request::View(slug.to_owned(), generation, send));
            anyhow::ensure!(reply.await?, "view update failed");
        } else {
            self.db.record_view(slug, generation).await?;
        }
        Ok(())
    }
}

// One autocommitted statement. Group on both identity fields and saturate
// before adding, so overlapping reads behave like successive guarded writes.
async fn write(conn: &mut SqliteConnection, views: &[(String, i64)]) -> Result<Vec<(i64, i64)>> {
    let mut sql = QueryBuilder::new("WITH pending(slug,generation) AS (");
    sql.push_values(views, |mut row, (slug, generation)| {
        row.push_bind(slug).push_bind(*generation);
    });
    sql.push(
        ") UPDATE posts AS b SET views=b.views+min(v.n,9223372036854775807-b.views)
        FROM (SELECT slug,generation,count(*) AS n FROM pending GROUP BY slug,generation) v
        CROSS JOIN (SELECT strftime('%Y-%m-%d %H:%M:%f','now') AS cutoff) clock
        WHERE b.slug=v.slug AND b.generation=v.generation AND b.views<9223372036854775807 AND ",
    )
    .push(adjacent::VISIBLE)
    .push(" RETURNING id,views");
    Ok(sql.build_query_as().fetch_all(conn).await?)
}

async fn serve(mut conn: SqliteConnection, mut rx: mpsc::Receiver<Request>) {
    let mut state = PublicSnapshot {
        revision: PublicRevision::default(),
        second: 0,
        views: Arc::default(),
    };
    let mut last_probe = None;
    let mut requests = Vec::new();
    let mut probes = Vec::new();
    let mut views = Vec::new();
    let mut receipts = Vec::new();
    // Drain only already-queued work. A solitary reader pays no batching delay.
    while rx.recv_many(&mut requests, 128).await != 0 {
        for request in requests.drain(..) {
            match request {
                Request::Probe(tx) => probes.push(tx),
                Request::View(slug, generation, tx) => {
                    views.push((slug, generation));
                    receipts.push(tx);
                }
            }
        }
        if !views.is_empty() {
            let result = write(&mut conn, &views).await;
            views.clear();
            let ok = result.is_ok();
            if let Ok(counts) = result {
                Arc::make_mut(&mut state.views).extend(counts);
            }
            if !ok || state.views.len() > 512 {
                state.revision.0 += 1;
                state.views = Arc::default();
            }
            for tx in receipts.drain(..) {
                let _ = tx.send(ok);
            }
        }
        if !probes.is_empty() {
            // Include the partial-index predicate so posts_latest serves a
            // single seek. Custom post triggers can cause side effects on a
            // view write that data_version cannot see. Bypass reuse then.
            let probe = sqlx::query_as::<_, (i64, Option<String>, i64)>(
                "SELECT data_version, (SELECT MAX(published_at) FROM posts WHERE NOT withdrawn
                 AND published_at <= strftime('%Y-%m-%d %H:%M:%f','now')), unixepoch()
                 FROM pragma_data_version WHERE NOT EXISTS (
                     SELECT 1 FROM sqlite_schema WHERE type='trigger' AND tbl_name='posts'
                 )",
            )
            .fetch_one(&mut conn)
            .await;
            let snapshot = probe.ok().map(|(version, due, second)| {
                let current = (version, due);
                if last_probe.as_ref() != Some(&current) {
                    last_probe = Some(current);
                    state.revision.0 += 1;
                    state.views = Arc::default();
                }
                state.second = second;
                state.clone()
            });
            if snapshot.is_none() {
                last_probe = None;
            }
            for tx in probes.drain(..) {
                let _ = tx.send(snapshot.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn one_statement_respects_generation_visibility_and_counter_limit() -> Result<()> {
        let mut conn = SqliteConnection::connect("sqlite::memory:").await?;
        sqlx::query(
            "CREATE TABLE posts(id INTEGER PRIMARY KEY,slug TEXT,generation INTEGER,
                       withdrawn BOOLEAN,published_at TEXT,views INTEGER)",
        )
        .execute(&mut conn)
        .await?;
        sqlx::query(
            "INSERT INTO posts VALUES
            (1,'same',2,0,'2000-01-01',10),(2,'hidden',2,1,'2000-01-01',10),
            (3,'later',2,0,'2999-01-01',10),(4,'full',2,0,'2000-01-01',9223372036854775806)",
        )
        .execute(&mut conn)
        .await?;
        let mut changes = write(
            &mut conn,
            &[
                ("same".into(), 1),
                ("same".into(), 2),
                ("same".into(), 2),
                ("hidden".into(), 2),
                ("later".into(), 2),
                ("full".into(), 2),
                ("full".into(), 2),
            ],
        )
        .await?;
        changes.sort();
        assert_eq!(changes, [(1, 12), (4, i64::MAX)]);
        Ok(())
    }

    #[tokio::test]
    async fn cached_ranking_includes_new_leaders_and_resets_on_external_commits() -> Result<()> {
        use crate::{RecommendationAudience::Anonymous, RecommendationRequest::Home};
        let dir = tempfile::tempdir()?;
        let url = format!("sqlite://{}", dir.path().join("rank.db").display());
        let db = Database::connect(&url).await?;
        db.install("Notes", "owner", "fixture").await?;
        let mut conn = SqliteConnection::connect(&url).await?;
        sqlx::query(
            "WITH RECURSIVE ids(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM ids WHERE i<32)
            INSERT INTO posts(id,author_id,slug,title,body,excerpt,word_count,published_at)
            SELECT i,1,'note-'||i,'Note','Text','Text',1,'2025-01-01 00:00:00' FROM ids",
        )
        .execute(&mut conn)
        .await?;
        let clock = db.public_read_clock();
        let first = clock.snapshot().await.unwrap();
        let ranking = db.home_ranking(None).await?;
        let initial = ranking.select(&first);
        for id in [12, 11, 12] {
            clock.record_view(&format!("note-{id}"), 0).await?;
        }
        let hot = clock.snapshot().await.unwrap();
        assert_eq!(first.revision, hot.revision);
        assert_eq!(first.views(12, 0), 0);
        assert_eq!(hot.views(12, 0), 2);
        assert_ne!(ranking.select(&hot), initial);
        let cached = db.home_cards(ranking.select(&hot)).await?;
        let live = db.recommended_posts(Home, Anonymous(None)).await?;
        let ids =
            |r: crate::RecommendationList| r.items.into_iter().map(|p| p.id).collect::<Vec<_>>();
        assert_eq!(ids(cached), ids(live));
        sqlx::query("UPDATE posts SET views=0 WHERE id=12")
            .execute(&mut conn)
            .await?;
        clock.record_view("note-11", 0).await?;
        let changed = clock.snapshot().await.unwrap();
        assert_ne!(changed.revision, hot.revision);
        assert_eq!(changed.views(12, 0), 0);
        Ok(())
    }
}
