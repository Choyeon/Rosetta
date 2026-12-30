//! No host adapter. Only embedding code can supply observations or a finite
//! dependency plan. All mutations are confined to this router's snapshot.
use super::*;
use std::collections::{BTreeMap, VecDeque};

const TOOLS: [&str; 9] = [
    "python",
    "uv",
    "node",
    "pnpm",
    "postgresql",
    "redis",
    "npm",
    "pip",
    "sqlite",
];

#[derive(Default)]
pub struct Dependency {
    pub available: bool,
    pub version: String,
    pub required: String,
    pub message: String,
}

#[derive(Default)]
pub struct Snapshot {
    pub os_name: String,
    pub os_version: String,
    pub os_type: String,
    pub processor: String,
    pub architecture: String,
    pub cpu_count: u32,
    pub hostname: String,
    pub python_path: String,
    pub volume: String,
    pub memory_bytes: u64,
    pub available_bytes: u64,
    pub disk_bytes: u64,
    pub free_bytes: u64,
    pub database_ready: bool,
    pub redis_ready: bool,
    pub tools: BTreeMap<String, Dependency>,
    /// Explicit allowlist of simulated jobs. Some(version) succeeds, None fails.
    /// No path, command, or job name is taken from an HTTP request.
    pub plan: BTreeMap<String, Option<String>>,
}

#[derive(Clone)]
pub struct Diagnostics(Arc<std::sync::Mutex<Snapshot>>);
impl Diagnostics {
    pub fn new(snapshot: Snapshot) -> Self {
        Self(Arc::new(std::sync::Mutex::new(snapshot)))
    }
    fn lock(&self) -> std::sync::MutexGuard<'_, Snapshot> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

type Source = Option<Extension<Diagnostics>>;
type Legacy = Option<Extension<Synthetic>>;

fn project(source: Source, legacy: Legacy, view: fn(&Snapshot) -> Value) -> Response {
    let body = if let Some(Extension(d)) = source {
        view(&d.lock())
    } else if let Some(Extension(sample)) = legacy {
        view(&Snapshot::from(sample))
    } else {
        return unavailable();
    };
    Json(body).into_response()
}

pub(super) async fn dependencies(source: Source, legacy: Legacy) -> Response {
    project(source, legacy, Snapshot::dependencies)
}
pub(super) async fn system(source: Source, legacy: Legacy) -> Response {
    project(source, legacy, Snapshot::system)
}
pub(super) async fn environment(source: Source, legacy: Legacy) -> Response {
    project(source, legacy, Snapshot::environment)
}

impl From<Synthetic> for Snapshot {
    fn from(sample: Synthetic) -> Self {
        let mut s = Self {
            os_name: "fixture".into(),
            os_version: "0".into(),
            os_type: "fixture".into(),
            processor: "virtual".into(),
            architecture: "virtual".into(),
            cpu_count: 2,
            hostname: "fixture.invalid".into(),
            memory_bytes: 2048 << 20,
            available_bytes: 1024 << 20,
            disk_bytes: 20 << 30,
            free_bytes: 10 << 30,
            database_ready: matches!(sample.postgres, Probe::Ready),
            ..Self::default()
        };
        for name in TOOLS {
            let available = match name {
                "node" | "npm" => sample.node_available,
                "python" | "postgresql" | "pip" | "sqlite" => true,
                _ => false,
            };
            if available {
                s.tools.insert(
                    name.into(),
                    Dependency {
                        available,
                        version: "fixture".into(),
                        ..Default::default()
                    },
                );
            }
        }
        s
    }
}

fn usage(total: u64, free: u64) -> (u64, u64) {
    let used = total.saturating_sub(free);
    let percent = if total == 0 {
        0
    } else {
        (100.0 * used as f64 / total as f64).round_ties_even() as u64
    };
    (used, percent)
}

impl Snapshot {
    fn dependencies(&self) -> Value {
        let mut body = json!({"success":true,"synthetic":true});
        let missing = Dependency::default();
        for name in TOOLS {
            let dep = self.tools.get(name).unwrap_or(&missing);
            let message = if !dep.message.is_empty() {
                &dep.message
            } else if dep.available {
                "已安装"
            } else {
                "未检测到"
            };
            body[name] = json!({"available":dep.available,"version":dep.version,"required":dep.required,"message":message});
        }
        body
    }

    fn system(&self) -> Value {
        let units = |bytes: u64, unit: u64| (bytes as f64 / unit as f64).round_ties_even() as u64;
        json!({"success":true,"synthetic":true,"os_name":self.os_name,"os_version":self.os_version,
            "os_type":self.os_type,"processor":self.processor,"architecture":self.architecture,
            "total_memory_mb":units(self.memory_bytes,1<<20),"available_memory_mb":units(self.available_bytes,1<<20),
            "disk_total_gb":units(self.disk_bytes,1<<30),"disk_free_gb":units(self.free_bytes,1<<30),
            "python_version":self.tools.get("python").map_or("",|d| d.version.as_str()),
            "python_path":self.python_path,"cpu_count":self.cpu_count,"hostname":self.hostname})
    }

    fn environment(&self) -> Value {
        let version = |name: &str| {
            let dep = self.tools.get(name);
            let value = dep
                .filter(|d| d.available && !d.version.is_empty())
                .map(|d| &d.version);
            let error = dep
                .map(|d| d.message.as_str())
                .filter(|m| !m.is_empty())
                .unwrap_or("未检测到版本");
            json!({"ok":value.is_some(),"value":value,"error":value.is_none().then_some(error)})
        };
        let uv = self.tools.get("uv").is_some_and(|d| d.available);
        let (disk, free) = (self.disk_bytes >> 30, self.free_bytes >> 30);
        let (ram, avail) = (self.memory_bytes >> 20, self.available_bytes >> 20);
        let (used_gb, disk_pct) = usage(disk, free);
        let (used_mb, ram_pct) = usage(ram, avail);
        let gb = |mb: u64| (mb as f64 / 1024.0 * 10.0).round_ties_even() / 10.0;
        let summary = format!(
            "{} · {} · {} CPU",
            self.os_name, self.architecture, self.cpu_count
        );
        json!({"success":true,"synthetic":true,"python_version":version("python"),
            "uv_installed":{"ok":uv,"value":uv,"error":(!uv).then_some("未检测到 uv")},
            "uv_version":version("uv"),"node_version":version("node"),"pnpm_version":version("pnpm"),
            "database_connectivity":{"ok":self.database_ready,"value":self.database_ready,"error":(!self.database_ready).then_some("合成数据库不可用")},
            "redis_connectivity":{"ok":true,"value":self.redis_ready,"error":(!self.redis_ready).then_some("Redis 不可用（可选组件）")},
            "disk_free_gb":{"ok":free>=2,"value":free,"error":(free<2).then_some("建议至少保留 2 GB 空间"),
                "display":format!("可用 {free} GB / 总量 {disk} GB · 使用率 {disk_pct}% · 卷 {}",self.volume),
                "os_summary":summary,"total_gb":disk,"used_gb":used_gb,"usage_pct":disk_pct,"path":self.volume},
            "memory_free_mb":{"ok":avail>=1024,"value":avail,"error":(avail<1024).then_some("建议至少保留 1 GB 内存"),
                "display":format!("可用 {} GB / 总量 {} GB · 使用率 {ram_pct}%",gb(avail),gb(ram)),
                "cpu_count":self.cpu_count,"cpu_name":self.processor,"arch":self.architecture,"total_mb":ram,
                "used_mb":used_mb,"usage_pct":ram_pct,"avail_gb":gb(avail),"total_gb":gb(ram),"used_gb":gb(used_mb),"os_summary":summary}})
    }
}

pub(super) async fn install(
    State(s): State<App>,
    source: Source,
    streams: Option<Extension<Streams>>,
) -> Result<Response> {
    pending(&s, |_| {
        let Some(Extension(diagnostics)) = source else {
            return unavailable();
        };
        let mut snapshot = diagnostics.lock();
        simulate(&mut snapshot, streams.map(|Extension(s)| s))
    })
    .await
}

// The optional backend and frontend batches run after their toolchain.
// Nothing here accepts or constructs an executable command.
fn simulate(snapshot: &mut Snapshot, streams: Option<Streams>) -> Response {
    let mut queue: VecDeque<_> = TOOLS
        .into_iter()
        .chain(["backend", "frontend"])
        .filter_map(|name| {
            snapshot
                .plan
                .get(name)
                .map(|outcome| (name, outcome.clone()))
        })
        .collect();
    let total = queue.len();
    if total == 0 {
        return unavailable();
    }
    let journal = streams.map(|s| s.dependencies);
    if let Some(j) = &journal
        && !j.publish(Progress::Step(0))
    {
        // Previous batch has a terminal event. Preserve waiting subscribers
        // on the first run, and replace only a completed journal.
        j.clear();
        j.publish(Progress::Step(0));
    }
    let (mut success, mut failed, mut skipped) = (0, 0, 0);
    let mut results = json!({});
    let mut logs = Vec::new();
    while let Some((name, target)) = queue.pop_front() {
        let prerequisite = match name {
            "backend" => Some("uv"),
            "frontend" => Some("pnpm"),
            _ => None,
        };
        let ready =
            prerequisite.is_none_or(|tool| snapshot.tools.get(tool).is_some_and(|d| d.available));
        let dep = snapshot.tools.entry(name.into()).or_default();
        let (status, message) = if dep.available {
            skipped += 1;
            ("skipped", "合成依赖已满足")
        } else if let Some(version) = target.filter(|v| ready && !v.trim().is_empty()) {
            dep.version = version;
            dep.available = true;
            dep.message = "合成安装成功".into();
            success += 1;
            ("success", "合成安装成功")
        } else {
            failed += 1;
            (
                "failed",
                if ready {
                    "合成安装失败"
                } else {
                    "合成工具链未就绪"
                },
            )
        };
        results[name] = json!({"status":status,"message":message,"duration":null});
        logs.push(json!({"name":name,"status":status,"message":message}));
        if let Some(j) = &journal {
            j.publish(Progress::Step(((total - queue.len()) * 100 / total) as u8));
        }
    }
    if let Some(j) = journal {
        j.publish(if failed == 0 {
            Progress::Done
        } else {
            Progress::Error
        });
    }
    Json(json!({"synthetic":true,"executed":false,"total":total,"success":success,
            "failed":failed,"skipped":skipped,"all_success":failed==0,"results":results,"logs":logs})).into_response()
}
