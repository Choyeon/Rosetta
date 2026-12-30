//! Instance-local maintenance. Never invoke Alembic, connect to Redis, or accept a DSN.
use super::*;
use axum::extract::rejection::JsonRejection;
use public::{ArticleView, CacheKey, Document};
use rosetta_web::admin_tools::{CACHE, MIGRATIONS, MODES, MigrationView, Revision};
use serde_json::Value;

pub(super) fn api() -> Router<App> {
    Router::new()
        .route("/api/admin/cache/status", get(cache_status))
        .route("/api/admin/cache/flush", post(flush))
        .route("/api/admin/alembic/status", get(status))
        .route("/api/admin/alembic/upgrade", post(upgrade))
}

pub(super) fn routes(l: Lang) -> Router<App> {
    Router::new()
        .route(&l.path(CACHE), get(cache_page).post(flush_form))
        .route(&l.path(MIGRATIONS), get(migration_page).post(upgrade_form))
}

// A synthetic DAG in topological order. An unknown head must never read as current.
const REVISIONS: &[Revision] = &[
    Revision {
        version: "demo-base",
        message: "Base",
        parents: &[],
    },
    Revision {
        version: "demo-index",
        message: "Index",
        parents: &["demo-base"],
    },
    Revision {
        version: "demo-view",
        message: "View",
        parents: &["demo-base"],
    },
    Revision {
        version: "demo-head",
        message: "Merge",
        parents: &["demo-index", "demo-view"],
    },
];

pub(super) struct Rehearsal(Vec<&'static str>);
impl Default for Rehearsal {
    fn default() -> Self {
        Self(vec!["demo-index"])
    }
}

impl Rehearsal {
    fn report(&self) -> Result<MigrationView> {
        let mut ancestors = std::collections::HashSet::new();
        let mut stack = self.0.clone();
        while let Some(id) = stack.pop() {
            if ancestors.insert(id) {
                let rev = REVISIONS
                    .iter()
                    .find(|r| r.version == id)
                    .ok_or(Failure::Internal)?;
                stack.extend_from_slice(rev.parents);
            }
        }
        let (applied, pending): (Vec<_>, Vec<_>) = REVISIONS
            .iter()
            .partition(|r| ancestors.contains(r.version));
        let latest = REVISIONS.last().ok_or(Failure::Internal)?.version;
        let current = applied.last().map_or("", |r| r.version);
        Ok(MigrationView {
            current,
            latest,
            applied,
            pending,
        })
    }

    fn advance(&mut self) -> Result<()> {
        let target = self.report()?.latest;
        self.0 = vec![target];
        Ok(())
    }
}

async fn status(State(s): State<App>, _: Staff) -> Result<Json<Value>> {
    let view = s.rehearsal.lock().await.report()?;
    let row = |r: &&Revision| json!({"version":r.version,"message":r.message});
    Ok(Json(json!({
        "current_version":view.current,"latest_version":view.latest,"is_latest":view.is_latest(),
        "pending":view.pending.iter().map(row).collect::<Vec<_>>(),
        "applied":view.applied.iter().map(|r|{let mut v=row(r);v["applied_at"]=Value::Null;v}).collect::<Vec<_>>()
    })))
}

async fn advance(s: &Service, actor: Staff, headers: &HeaderMap) -> Result<()> {
    let _guard = s.active_staff_lock(actor, headers).await?;
    let mut rehearsal = s.rehearsal.lock().await;
    let mut audit = s.audit.lock().await;
    rehearsal.advance()?;
    audit.record(actor.id, audit_logs::Event::Upgrade);
    Ok(())
}

async fn upgrade(State(s): State<App>, actor: Staff, headers: HeaderMap) -> Result<Json<Value>> {
    advance(&s, actor, &headers).await?;
    Ok(Json(
        json!({"success":true,"message":"隔离演练已升级到 demo-head。未修改数据库。"}),
    ))
}

async fn migration_page(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    _: Staff,
) -> Result<Html<String>> {
    Ok(Html(
        s.page(l).migrations(&s.rehearsal.lock().await.report()?),
    ))
}

#[derive(Deserialize)]
struct Confirmation {
    confirm: String,
}
async fn upgrade_form(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    actor: Staff,
    headers: HeaderMap,
    Form(input): Form<Confirmation>,
) -> Result<Response> {
    if input.confirm != "upgrade head" {
        return Err(Failure::Invalid);
    }
    advance(&s, actor, &headers).await?;
    Ok(redirect(l, MIGRATIONS))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Flush {
    #[serde(default = "all")]
    mode: String,
}

fn all() -> String {
    "all".into()
}

// Use typed application cache keys instead of prefix matching. HTML fragments
// and settings are embedded in rendered pages. No auth or rate-limit store is in scope.
fn matches_mode(mode: &str, key: &CacheKey) -> bool {
    match key {
        CacheKey::Sitemap(_) => mode == "all",
        CacheKey::Page(Document::Rss(..), _) => matches!(mode, "all" | "post_list" | "settings"),
        CacheKey::Page(..) => matches!(mode, "all" | "post_list" | "settings" | "fragments"),
        CacheKey::Article(_, _, kind, ..) => {
            mode == "all"
                || mode == "post_detail"
                || (*kind == ArticleView::Html && matches!(mode, "settings" | "fragments"))
        }
    }
}

fn count(s: &Service) -> usize {
    s.pages.iter().count()
        + s.site_stats.iter().count()
        + s.exploration.iter().count()
        + s.hot_reads.iter().count()
        + s.home_rankings.iter().count()
}

async fn cache_status(State(s): State<App>, _: Staff) -> Json<Value> {
    Json(json!({"backend":"memory","keys":count(&s),"memory_used_bytes":null,"hit_rate":null}))
}

async fn invalidate(s: &Service, actor: Staff, headers: &HeaderMap, mode: &str) -> Result<usize> {
    if !MODES.contains(&mode) {
        return Err(Failure::Invalid);
    }
    let _guard = s.active_staff_lock(actor, headers).await?;
    let deleted = if mode == "all" {
        let n = count(s);
        s.changed();
        s.exploration.invalidate_all();
        n
    } else {
        let keys: Vec<_> = s
            .pages
            .iter()
            .filter_map(|(k, _)| matches_mode(mode, &k.1).then_some(k))
            .collect();
        let mut removed = 0;
        for key in keys {
            removed += usize::from(s.pages.remove(key.as_ref()).await.is_some());
        }
        if matches!(mode, "post_list" | "settings" | "fragments") {
            removed += s.hot_reads.iter().count() + s.home_rankings.iter().count();
            s.hot_reads.invalidate_all();
            s.home_rankings.invalidate_all();
        }
        removed
    };
    s.audit
        .lock()
        .await
        .record(actor.id, audit_logs::Event::Flush(deleted));
    Ok(deleted)
}

async fn flush(
    State(s): State<App>,
    actor: Staff,
    headers: HeaderMap,
    body: std::result::Result<Json<Flush>, JsonRejection>,
) -> Result<Json<Value>> {
    let mode = body.map_err(|_| Failure::Invalid)?.0.mode;
    let deleted = invalidate(&s, actor, &headers, &mode).await?;
    Ok(Json(
        json!({"mode":mode,"deleted_keys":deleted,"message":format!("已清退进程内业务缓存（{mode}），保留会话、限流与锁。")}),
    ))
}

async fn cache_page(State(s): State<App>, Extension(l): Extension<Lang>, _: Staff) -> Html<String> {
    Html(s.page(l).cache_tools(count(&s), None))
}

#[derive(Deserialize)]
struct FlushForm {
    mode: String,
    confirm: Option<String>,
}

async fn flush_form(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    actor: Staff,
    headers: HeaderMap,
    Form(input): Form<FlushForm>,
) -> Result<Html<String>> {
    let expected = if input.mode == "all" {
        "全部清退"
    } else {
        "flush"
    };
    if input.confirm.as_deref() != Some(expected) {
        return Err(Failure::Invalid);
    }
    let deleted = invalidate(&s, actor, &headers, &input.mode).await?;
    Ok(Html(s.page(l).cache_tools(count(&s), Some(deleted))))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn migration_ancestry_handles_branches_empty_and_corrupt_heads() {
        let empty = Rehearsal(vec![]).report().unwrap();
        assert!(!empty.is_latest() && empty.applied.is_empty() && empty.current.is_empty());
        let mut branches = Rehearsal(vec!["demo-view", "demo-index"]);
        let report = branches.report().unwrap();
        assert_eq!(report.applied.len(), 3);
        assert_eq!(report.pending[0].version, "demo-head");
        branches.advance().unwrap();
        assert!(branches.report().unwrap().is_latest());
        let mut bad = Rehearsal(vec!["missing"]);
        assert!(matches!(bad.report(), Err(Failure::Internal)));
        assert!(matches!(bad.advance(), Err(Failure::Internal)));
        assert_eq!(bad.0, ["missing"]);
    }
}
