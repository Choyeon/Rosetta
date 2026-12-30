//! Staff-only, synthetic migration rehearsal. No configurable database URLs,
//! process launches or access to application tables from the worker.
use super::*;
use serde_json::Value;
use tokio::task::AbortHandle;

const SOURCE: &str = "sample://sqlite/source";
const TARGET: &str = "sample://sqlite/target";
type Jobs = Arc<Mutex<Option<Job>>>;

pub(super) fn api() -> Router<App> {
    let jobs: Jobs = Arc::default();
    Router::new()
        .route("/api/admin/migration/presets", get(presets))
        .route("/api/admin/migration/status", get(status))
        .route("/api/admin/migration/cancel", post(cancel))
        .route("/api/admin/migration/start", post(start))
        .layer(Extension(jobs))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    source: String,
    target: String,
    #[serde(default)]
    dry_run: bool,
    #[serde(default)]
    skip_schema: bool,
}

struct Job {
    id: String,
    actor: String,
    created: f64,
    finished: Option<f64>,
    dry_run: bool,
    skip_schema: bool,
    status: &'static str,
    events: Vec<Value>,
    errors: Vec<&'static str>,
    task: AbortHandle,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn now() -> f64 {
    time::OffsetDateTime::now_utc().unix_timestamp_nanos() as f64 / 1e9
}

impl Job {
    fn finish(&mut self, status: &'static str, event: Value) {
        self.finished = Some(now());
        self.status = status;
        self.events.push(event);
    }
    fn view(&self) -> Value {
        // A rehearsal emits at most five stages. Never return request URLs or driver errors.
        json!({"job_id":self.id,"source":SOURCE,"target":TARGET,"created_by":self.actor,
            "created_at":self.created,"started_at":self.created,"finished_at":self.finished,
            "status":self.status,"dry_run":self.dry_run,"skip_schema":self.skip_schema,
            "latest_progress":self.events.last(),"events_count":self.events.len(),
            "events_tail":self.events,"errors":self.errors,"warnings":[],"synthetic":true})
    }
}

async fn presets(_: Staff) -> Json<Value> {
    Json(
        json!({"success":true,"presets":{"sqlite_default":SOURCE,"current_database":TARGET},"synthetic":true}),
    )
}
async fn status(_: Staff, Extension(jobs): Extension<Jobs>) -> Json<Value> {
    let current = jobs.lock().await;
    Json(json!({"success":true,"job":current.as_ref().map(Job::view)}))
}
fn error(code: Status, detail: &str) -> Response {
    (code, Json(json!({"detail":detail}))).into_response()
}

async fn start(
    State(s): State<App>,
    actor: Staff,
    headers: HeaderMap,
    Extension(jobs): Extension<Jobs>,
    Json(input): Json<Input>,
) -> Result<Response> {
    let _guard = s.active_staff_lock(actor, &headers).await?;
    if input.source != SOURCE || input.target != TARGET {
        return Ok(error(Status::UNPROCESSABLE_ENTITY, "仅支持内置隔离样本"));
    }
    let username =
        s.db.user(actor.id)
            .await?
            .ok_or(Failure::Unauthorized)?
            .username;
    let mut current = jobs.lock().await;
    if let Some(job) = current.as_ref().filter(|j| j.status == "running") {
        return Ok(error(
            Status::CONFLICT,
            &format!("已有迁移任务运行中: {}", job.id),
        ));
    }
    let id = format!("{:032x}", rand::random::<u128>());
    let task = tokio::spawn(worker(
        Arc::downgrade(&jobs),
        id.clone(),
        input.dry_run,
        input.skip_schema,
    ));
    let job = Job {
        id,
        actor: username,
        created: now(),
        finished: None,
        dry_run: input.dry_run,
        skip_schema: input.skip_schema,
        status: "running",
        events: vec![json!({"stage":"init","message":"隔离 SQLite 合成样本"})],
        errors: Vec::new(),
        task: task.abort_handle(),
    };
    let snapshot = job.view();
    *current = Some(job);
    tracing::info!(
        actor = actor.id,
        dry_run = input.dry_run,
        "migration.sample.started"
    );
    Ok(Json(json!({"success":true,"job":snapshot})).into_response())
}

async fn worker(
    jobs: std::sync::Weak<Mutex<Option<Job>>>,
    id: String,
    dry_run: bool,
    skip_schema: bool,
) {
    // Keep a short cancellation window before opening either in-memory connection.
    tokio::time::sleep(Duration::from_millis(250)).await;
    let result = rosetta_database::migration_sample::run(dry_run, skip_schema).await;
    let Some(jobs) = jobs.upgrade() else { return };
    let mut current = jobs.lock().await;
    let Some(job) = current
        .as_mut()
        .filter(|j| j.id == id && j.status == "running")
    else {
        return;
    };
    match result {
        Ok(rows) => {
            job.events
                .push(json!({"stage":"pre_copy","tables":["samples"],"tables_total":1}));
            if !dry_run {
                job.events
                    .push(json!({"stage":"copy","table":"samples","rows_done":rows}));
            }
            job.events
                .push(json!({"stage":"verify","table":"samples","src_count":rows}));
            job.finish(
                "done",
                json!({"stage":"done","tables_done":1,"rows_total":rows}),
            );
        }
        Err(_) => {
            let reason = if skip_schema {
                "空白样本目标缺少表结构"
            } else {
                "合成样本校验失败"
            };
            job.errors.push(reason);
            job.finish("error", json!({"stage":"error","message":reason}));
        }
    }
    tracing::info!(status = job.status, "migration.sample.finished");
}

async fn cancel(
    State(s): State<App>,
    actor: Staff,
    headers: HeaderMap,
    Extension(jobs): Extension<Jobs>,
) -> Result<Response> {
    let _guard = s.active_staff_lock(actor, &headers).await?;
    let mut current = jobs.lock().await;
    let Some(job) = current.as_mut() else {
        return Ok(error(Status::NOT_FOUND, "当前没有迁移任务"));
    };
    if job.status != "running" {
        return Ok(error(Status::BAD_REQUEST, "任务未在运行"));
    }
    job.task.abort();
    job.finish("cancelled", json!({"stage":"cancelled"}));
    tracing::info!(actor = actor.id, "migration.sample.cancelled");
    Ok(Json(json!({"success":true,"job":job.view()})).into_response())
}
