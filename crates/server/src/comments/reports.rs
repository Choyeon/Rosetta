//! Public receipts contain no reporter or moderation data.
use super::*;
use rosetta_database::{
    reactions::Surface,
    reports::{Input, Reason, Receipt, Refusal},
};
use std::net::IpAddr;

async fn file(
    s: &Service,
    user: Option<&User>,
    id: i64,
    ip: IpAddr,
    input: Input,
    surface: Surface<'_>,
) -> Result<Receipt> {
    s.db.report_comment(id, user, ip, input, surface)
        .await?
        .map_err(|e| match e {
            Refusal::Invalid => Failure::Invalid,
            Refusal::Missing => Failure::CommentMissing,
            Refusal::Own => Failure::SelfReport,
            Refusal::Denied => Failure::Unauthorized,
        })
}

pub(super) async fn create(
    State(s): State<App>,
    peer: likes::Peer,
    uri: axum::http::Uri,
    Path(raw): Path<String>,
    Query(params): Query<Vec<(String, String)>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let l = public::query_language(&params, &headers);
    let legacy = uri.path().starts_with("/api/comments/");
    let ip = likes::address(peer);
    if let Some(response) = likes::throttle(&s, &s.comment_reports, ip, l, false).await {
        return response;
    }
    let result = async {
        let id = legacy_read::integer(&raw).ok_or(Failure::Invalid)?;
        let input = moderation::parse_object(&body, &headers)?;
        let _guard = s.writes.lock().await;
        let user = viewer(&s, &headers).await?;
        file(&s, user.as_ref(), id, ip, input, Surface::Api).await
    }
    .await;
    match result {
        Ok(receipt)=>{
            let status=if receipt.duplicate {Status::OK}else{Status::CREATED};
            let data=json!({"id":receipt.id,"comment_id":receipt.comment_id,"status":receipt.status,
                "duplicate":receipt.duplicate,"message":rosetta_web::report_notice(l,receipt.duplicate)});
            if legacy {(status,Json(data)).into_response()} else {(status,ok(data)).into_response()}
        }
        Err(Failure::CommentMissing) if legacy=>(Status::NOT_FOUND,Json(json!({
            "success":false,"error_code":"NOT_FOUND","message":Failure::CommentMissing.message(l)
        }))).into_response(),
        Err(e)=>error(e,legacy,l),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReportForm {
    id: i64,
    confirm: String,
    page: u32,
    thread: Option<i64>,
    reason: Reason,
    detail: Option<String>,
}

pub(crate) async fn submit(
    State(s): State<App>,
    peer: likes::Peer,
    Extension(l): Extension<Lang>,
    Path(slug): Path<String>,
    headers: HeaderMap,
    input: std::result::Result<Form<ReportForm>, axum::extract::rejection::FormRejection>,
) -> Response {
    let ip = likes::address(peer);
    if let Some(response) = likes::throttle(&s, &s.comment_reports, ip, l, true).await {
        return response;
    }
    let result = async {
        let Form(form) = input.map_err(|_| Failure::Invalid)?;
        if !articles::valid_slug(&slug)
            || form.id <= 0
            || form.page == 0
            || form.thread.is_some_and(|id| id <= 0)
        {
            return Err(Failure::Invalid);
        }
        let _guard = s.writes.lock().await;
        let user = viewer(&s, &headers).await?;
        let head =
            s.db.article_head(&slug)
                .await?
                .ok_or(Failure::CommentMissing)?;
        if form.confirm
            != history::edition(user.as_ref().map_or(0, |u| u.id), &slug, head.generation)
        {
            return Err(Failure::Stale);
        }
        let surface = Surface::Discussion {
            slug: &slug,
            generation: head.generation,
        };
        let input = Input {
            reason: form.reason,
            detail: form.detail,
        };
        let receipt = file(&s, user.as_ref(), form.id, ip, input, surface).await?;
        let notice = if receipt.duplicate {
            "duplicate"
        } else {
            "reported"
        };
        let mut path = format!("/comments/{slug}?{notice}={}", form.id);
        if let Some(root) = form.thread {
            path.push_str(&format!("&thread={root}"));
        }
        Ok(format!(
            "{}#comment-{}",
            rosetta_web::list_path(&path, form.page),
            form.id
        ))
    }
    .await;
    match result {
        Ok(path) => redirect(l, &path),
        Err(e) => history::page_error(&s, l, e),
    }
}
