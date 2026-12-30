//! An explicit, process-local source distinct from the performance ring.
//! No middleware collects browser headers. Only injected samples and
//! authenticated synthetic pageview reports can enter this queue.
use super::*;
use axum::extract::rejection::JsonRejection;
use rosetta_web::monitoring::visits::{Listing, Row, Summary};
use std::collections::{HashSet, VecDeque};

mod agent;
pub(super) type Source = Option<Extension<Arc<SyntheticVisits>>>;
const MAX_ROWS: usize = 10_000;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Pageview {
    path: String,
    #[serde(default = "get_method")]
    method: String,
    ip: Option<String>,
    user_agent: Option<String>,
    referer: Option<String>,
    cookie_names: Option<String>,
    accept_language: Option<String>,
    status_code: u16,
    response_time_ms: u32,
}

fn get_method() -> String {
    "GET".into()
}

fn names(raw: &str) -> Option<String> {
    let mut names = Vec::new();
    for part in raw.split(';') {
        let name = part.split('=').next().unwrap_or_default().trim();
        if !name.is_empty()
            && !names.contains(&name)
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
        {
            names.push(name);
        }
    }
    (!names.is_empty()).then(|| names.join("; ").chars().take(255).collect())
}

impl Pageview {
    fn clean(mut self) -> Option<Self> {
        if !(1..=500).contains(&self.path.chars().count())
            || !(3..=10).contains(&self.method.len())
            || !self.method.bytes().all(|b| b.is_ascii_alphabetic())
            || !(100..=599).contains(&self.status_code)
            || self.response_time_ms > 3_600_000
        {
            return None;
        }
        for (value, limit) in [
            (&mut self.ip, 50),
            (&mut self.user_agent, 500),
            (&mut self.referer, 500),
            (&mut self.cookie_names, 255),
            (&mut self.accept_language, 100),
        ] {
            if let Some(s) = value {
                if s.chars().count() > limit {
                    return None;
                }
                *value = (!s.trim().is_empty()).then(|| s.trim().to_owned());
            }
        }
        self.ip = self.ip.filter(|ip| !ip.eq_ignore_ascii_case("unknown"));
        self.method.make_ascii_uppercase();
        self.cookie_names = self.cookie_names.as_deref().and_then(names);
        Some(self)
    }
}

#[derive(Serialize)]
struct Record {
    id: u64,
    #[serde(flatten)]
    fields: Pageview,
    #[serde(flatten)]
    agent: agent::Agent,
    is_bot: Option<bool>,
    user_id: Option<i64>,
    username: Option<String>,
    created_at: String,
    #[serde(skip)]
    time: OffsetDateTime,
}

#[derive(Default)]
struct Log {
    next: u64,
    history: VecDeque<Arc<Record>>,
    queue: VecDeque<Arc<Record>>,
}

impl Log {
    fn row(
        &mut self,
        fields: Pageview,
        time: OffsetDateTime,
        identity: Option<(i64, String)>,
    ) -> Record {
        self.next += 1;
        let agent = agent::parse(fields.user_agent.as_deref());
        let (user_id, username) = identity.unzip();
        let time = time.to_offset(time::UtcOffset::UTC);
        Record {
            id: self.next,
            fields,
            is_bot: Some(!agent.bot_name.is_empty()),
            agent,
            user_id,
            username,
            created_at: performance::timestamp(time),
            time,
        }
    }
}

pub struct SyntheticVisits {
    retention_days: u16,
    capacity: usize,
    verifier: Option<String>,
    log: std::sync::Mutex<Log>,
}

impl SyntheticVisits {
    pub fn new(retention_days: u16, capacity: usize) -> Self {
        Self {
            retention_days,
            capacity: capacity.min(MAX_ROWS),
            verifier: None,
            log: Default::default(),
        }
    }

    /// Startup only. Never read the deployed purge secret or retain plaintext.
    pub async fn with_reporting(mut self, synthetic_secret: &str) -> anyhow::Result<Self> {
        let key = synthetic_secret.trim();
        self.verifier = if key.is_empty() {
            None
        } else {
            Some(rosetta_auth::hash_password(key.into()).await?)
        };
        Ok(self)
    }

    /// Imported history keeps the existing tri-state classification.
    pub fn seed(
        &mut self,
        sample: Pageview,
        time: OffsetDateTime,
        is_bot: Option<bool>,
        identity: Option<(i64, String)>,
    ) -> bool {
        let Some(fields) = sample.clean() else {
            return false;
        };
        let log = self
            .log
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if log.history.len() >= MAX_ROWS {
            return false;
        }
        let mut row = log.row(fields, time, identity);
        row.is_bot = is_bot;
        log.history.push_back(Arc::new(row));
        true
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Log> {
        self.log
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn enqueue(&self, fields: Pageview) -> bool {
        let mut log = self.lock();
        if log.queue.len() >= self.capacity {
            return false;
        }
        let row = log.row(fields, OffsetDateTime::now_utc(), None);
        log.queue.push_back(Arc::new(row));
        true
    }

    // A staff read drains accepted reports as one batch. No background task
    // or real visit_logs table is involved. Sort outside the queue lock.
    fn snapshot(&self, now: OffsetDateTime) -> Vec<Arc<Record>> {
        let mut log = self.lock();
        while let Some(row) = log.queue.pop_front() {
            if log.history.len() >= MAX_ROWS {
                log.history.pop_front();
            }
            log.history.push_back(row);
        }
        if self.retention_days > 0 {
            let start = now - TimeDuration::days(i64::from(self.retention_days));
            log.history.retain(|r| r.time >= start);
        }
        let mut rows: Vec<_> = log.history.iter().cloned().collect();
        drop(log);
        rows.sort_unstable_by_key(|r| std::cmp::Reverse((r.time, r.id)));
        rows
    }

    pub(super) fn summary(&self, now: OffsetDateTime) -> Value {
        let rows = self.snapshot(now);
        let s = summarize(&rows, now);
        json!({"synthetic":true,"total":rows.len(),"today":s.today,"yesterday":s.yesterday,
            "week":s.week,"month":s.month,"unique_ips_today":s.unique_ips_today,
            "growth":s.growth,"trend":s.trend.iter().map(|(date,count)|json!({"date":date,"value":count})).collect::<Vec<_>>(),
            "retention_days":self.retention_days,"data_since":rows.last().map(|r|&r.created_at)})
    }
}

pub(super) async fn report(
    source: Source,
    headers: HeaderMap,
    payload: std::result::Result<Json<Pageview>, JsonRejection>,
) -> Result<Response> {
    let Extension(visits) = source.ok_or(Failure::Denied)?;
    let hash = visits.verifier.as_ref().ok_or(Failure::Denied)?;
    let mut keys = headers.get_all("x-rosetta-purge-secret").iter();
    let key = keys
        .next()
        .and_then(|h| h.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(Failure::Denied)?;
    let fields = payload
        .map_err(|_| Failure::Invalid)?
        .0
        .clean()
        .ok_or(Failure::Invalid)?;
    if keys.next().is_some() || !rosetta_auth::verify_password(hash.clone(), key.to_owned()).await {
        return Err(Failure::Denied);
    }
    Ok((
        Status::ACCEPTED,
        [("x-rosetta-source", "synthetic")],
        Json(json!({"recorded":visits.enqueue(fields)})),
    )
        .into_response())
}

fn summarize(rows: &[Arc<Record>], now: OffsetDateTime) -> Summary {
    let date = now.date();
    let mut ips = HashSet::new();
    let mut counts = [0usize; 30];
    for row in rows {
        let days = (date - row.time.date()).whole_days();
        if (0..30).contains(&days) {
            counts[days as usize] += 1;
            if days == 0
                && let Some(ip) = &row.fields.ip
            {
                ips.insert(ip);
            }
        }
    }
    let [today, yesterday, ..] = counts;
    Summary {
        today,
        yesterday,
        week: counts[..7].iter().sum(),
        month: counts.iter().sum(),
        unique_ips_today: ips.len(),
        growth: if yesterday == 0 {
            0.0
        } else {
            performance::round2((today as f64 - yesterday as f64) * 100.0 / yesterday as f64)
        },
        trend: (0..7)
            .rev()
            .map(|i| (date_label(date - TimeDuration::days(i as i64)), counts[i]))
            .collect(),
    }
}

#[derive(Deserialize)]
pub(super) struct Filters {
    days: Option<u16>,
    page: Option<usize>,
    page_size: Option<usize>,
    kind: Option<String>,
    ip: Option<String>,
    path: Option<String>,
    status: Option<String>,
}

struct Selection {
    rows: Vec<Arc<Record>>,
    listing: Listing,
}

fn select(source: Source, params: Params<Filters>) -> Result<Selection> {
    let Extension(visits) = source.ok_or(Failure::Missing)?;
    let Query(q) = params.map_err(|_| Failure::Invalid)?;
    let days = q.days.unwrap_or(7);
    let page = q.page.unwrap_or(1);
    let page_size = q.page_size.unwrap_or(50);
    let kind = q.kind.unwrap_or_else(|| "all".into());
    let ip = q.ip.unwrap_or_default();
    let path = q.path.unwrap_or_default();
    let status = q
        .status
        .filter(|s| !s.is_empty())
        .map(|s| s.parse::<u16>())
        .transpose()
        .map_err(|_| Failure::Invalid)?;
    if !(1..=365).contains(&days)
        || page == 0
        || !(10..=200).contains(&page_size)
        || !matches!(kind.as_str(), "all" | "bot" | "human")
        || ip.chars().count() > 64
        || path.chars().count() > 200
        || status.is_some_and(|s| !(100..=599).contains(&s))
    {
        return Err(Failure::Invalid);
    }
    let now = OffsetDateTime::now_utc();
    let start = now - TimeDuration::days(i64::from(days));
    let history = visits.snapshot(now);
    let data_since = history.last().map(|r| r.created_at.clone());
    let mut ips = HashSet::new();
    let (mut total, mut bot_total) = (0, 0);
    let mut rows = Vec::new();
    let offset = (page - 1).saturating_mul(page_size);
    for row in &history {
        let f = &row.fields;
        if row.time < start {
            break;
        }
        if !f.path.contains(&path)
            || !f.ip.as_deref().unwrap_or_default().contains(&ip)
            || status.is_some_and(|s| s != f.status_code)
        {
            continue;
        }
        if let Some(ip) = &f.ip {
            ips.insert(ip);
        }
        bot_total += usize::from(row.is_bot == Some(true));
        if kind != "all" && row.is_bot != Some(kind == "bot") {
            continue;
        }
        if total >= offset && rows.len() < page_size {
            rows.push(row.clone());
        }
        total += 1;
    }
    let listing = Listing {
        days,
        page,
        page_size,
        kind,
        ip,
        path,
        status,
        total,
        bot_total,
        unique_ips: ips.len(),
        retention_days: visits.retention_days,
        data_since,
        summary: summarize(&history, now),
    };
    Ok(Selection { rows, listing })
}

pub(super) async fn list(
    _staff: Staff,
    source: Source,
    params: Params<Filters>,
) -> Result<Json<Value>> {
    let Selection { rows, listing: f } = select(source, params)?;
    Ok(Json(
        json!({"synthetic":true,"items":rows.iter().map(Arc::as_ref).collect::<Vec<_>>(),
        "total":f.total,"page":f.page,"page_size":f.page_size,"days":f.days,"unique_ips":f.unique_ips,
        "bot_total":f.bot_total,"retention_days":f.retention_days,"data_since":f.data_since,"window_truncated":f.truncated()}),
    ))
}

pub(super) async fn page(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    _staff: Staff,
    source: Source,
    params: Params<Filters>,
) -> Result<Html<String>> {
    let Selection { rows, listing } = select(source, params)?;
    let items: Vec<_> = rows
        .iter()
        .map(|r| {
            let f = &r.fields;
            let a = &r.agent;
            Row {
                id: r.id,
                created: &r.created_at,
                path: &f.path,
                method: &f.method,
                status: f.status_code,
                ms: f.response_time_ms,
                ip: f.ip.as_deref(),
                ua: f.user_agent.as_deref(),
                referer: f.referer.as_deref(),
                cookies: f.cookie_names.as_deref(),
                language: f.accept_language.as_deref(),
                username: r.username.as_deref(),
                user_id: r.user_id,
                is_bot: r.is_bot,
                bot_name: &a.bot_name,
                device: a.device,
                os: format!("{} {}", a.os, a.os_version),
                browser: format!("{} {}", a.browser, a.browser_version),
            }
        })
        .collect();
    Ok(Html(s.page(l).visits(&listing, &items)))
}
