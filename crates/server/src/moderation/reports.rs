//! Both admin surfaces require current staff access before validating filters.
use super::*;
use rosetta_database::reports::{
    Decision, Queue as ReportQueue, Refusal as ReportRefusal, Status as ReportStatus, Updated,
};
use rosetta_web::report_path;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BrowseReports {
    status: Option<String>,
    page: Option<u32>,
    page_size: Option<u32>,
    lang: Option<String>,
}

type Params = std::result::Result<Query<BrowseReports>, axum::extract::rejection::QueryRejection>;

struct Window {
    status: Option<ReportStatus>,
    page: u32,
    size: u32,
}

impl Window {
    fn parse(params: Params) -> Result<Self> {
        let Query(q) = params.map_err(|_| Failure::Invalid)?;
        let page = q.page.unwrap_or(1);
        let size = q.page_size.unwrap_or(20);
        if page == 0 || !(1..=100).contains(&size) {
            return Err(Failure::Invalid);
        }
        let status = match q.status.as_deref().unwrap_or("open") {
            "open" => Some(ReportStatus::Open),
            "handled" => Some(ReportStatus::Handled),
            "dismissed" => Some(ReportStatus::Dismissed),
            "all" => None,
            _ => return Err(Failure::Invalid),
        };
        Ok(Self { status, page, size })
    }

    async fn read(&self, s: &Service, actor: &User) -> Result<ReportQueue> {
        s.db.comment_reports(actor, self.status, self.page.into(), self.size.into())
            .await?
            .ok_or(Failure::Unauthorized)
    }

    fn path(&self) -> String {
        report_path(self.status, self.size.into())
    }
}

pub(super) async fn list(
    State(s): State<App>,
    uri: OriginalUri,
    headers: HeaderMap,
    params: Params,
) -> Response {
    let l = public::detail_language(
        params.as_ref().ok().and_then(|q| q.lang.as_deref()),
        &headers,
    );
    let result = async {
        let actor = reviewer(&s, &headers).await?;
        Ok(json!(Window::parse(params)?.read(&s, &actor).await?))
    }
    .await;
    respond(&uri, l, result)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    status: Decision,
}

async fn resolve(s: &Service, actor: &User, id: i64, status: Decision) -> Result<Updated> {
    let _guard = s.writes.lock().await;
    s.db.resolve_report(actor, id, status)
        .await?
        .map_err(|e| match e {
            ReportRefusal::Missing => Failure::ReportMissing,
            ReportRefusal::Denied => Failure::Unauthorized,
            ReportRefusal::Invalid | ReportRefusal::Own => Failure::Invalid,
        })
}

pub(super) async fn update(
    State(s): State<App>,
    uri: OriginalUri,
    Path(raw): Path<String>,
    headers: HeaderMap,
    Query(params): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Response {
    let result = async {
        let actor = reviewer(&s, &headers).await?;
        let id = legacy_read::integer(&raw).ok_or(Failure::Invalid)?;
        let change: Change = parse_object(&body, &headers)?;
        Ok(json!(resolve(&s, &actor, id, change.status).await?))
    }
    .await;
    respond(&uri, public::query_language(&params, &headers), result)
}

pub(super) async fn page(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Extension(actor): Extension<User>,
    params: Params,
) -> Response {
    let Ok(window) = Window::parse(params) else {
        return public::not_found(&s, l);
    };
    match window.read(&s, &actor).await {
        Ok(queue) if i64::from(window.page) > queue.list.total_pages.max(1) => redirect(
            l,
            &list_path(&window.path(), queue.list.total_pages.max(1) as u32),
        ),
        Ok(queue) => Html(s.page(l).reports(&queue, window.status, actor.id)).into_response(),
        Err(e) => history::page_error(&s, l, e),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DecisionForm {
    id: i64,
    reviewer: i64,
    status: Decision,
}

pub(super) async fn submit(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Extension(actor): Extension<User>,
    params: Params,
    input: std::result::Result<Form<DecisionForm>, axum::extract::rejection::FormRejection>,
) -> Response {
    let Ok(window) = Window::parse(params) else {
        return public::not_found(&s, l);
    };
    let result = async {
        let Form(form) = input.map_err(|_| Failure::Invalid)?;
        if form.reviewer != actor.id {
            return Err(Failure::CommentChanged);
        }
        resolve(&s, &actor, form.id, form.status).await?;
        Ok(())
    }
    .await;
    form_response(&s, l, &list_path(&window.path(), window.page), result)
}
