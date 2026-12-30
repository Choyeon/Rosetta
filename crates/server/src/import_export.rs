//! Synchronous, bounded administrative transfers. No server-side file names or jobs.
use super::*;
use axum::extract::Multipart;
use rosetta_database::import_export::{self as db, MAX_BYTES};
use rosetta_web::import_export::{Notice, PATH};
use serde_json::Value;
mod archive;
mod export;
mod import;

const PROFILE: &str = "rosetta-content-1";
const MAX_MULTIPART: usize = MAX_BYTES + 64 * 1024;
const MD_LIMIT: usize = 1024 * 1024;

pub(super) fn api() -> Router<App> {
    Router::new()
        .route("/api/admin/backup/full", get(export::full))
        .route("/api/admin/backup/info", get(export::info))
        .route("/api/admin/export/markdown", get(export::markdown))
        .route("/api/admin/export/posts", get(export::posts))
        .route("/api/admin/backup/restore", post(restore))
        .route("/api/admin/import/markdown", post(markdown))
        .route("/api/admin/import/posts", post(posts))
        .layer(DefaultBodyLimit::max(MAX_MULTIPART))
}
pub(super) fn routes(l: Lang) -> Router<App> {
    Router::new()
        .route(&l.path(PATH), get(page).post(submit))
        .layer(DefaultBodyLimit::max(MAX_MULTIPART))
}
#[derive(Debug)]
enum Error {
    Bad(&'static str),
    Size,
    Internal,
    Auth(Failure),
}
type Result<T> = std::result::Result<T, Error>;
impl From<Failure> for Error {
    fn from(f: Failure) -> Self {
        Self::Auth(f)
    }
}
fn db_error(e: anyhow::Error) -> Error {
    if e.is::<db::TooLarge>() {
        Error::Size
    } else {
        Error::Internal
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, code, message) = match self {
            Self::Bad(m) => (Status::BAD_REQUEST, "BAD_REQUEST", m),
            Self::Size => (
                Status::PAYLOAD_TOO_LARGE,
                "PAYLOAD_TOO_LARGE",
                "Transfer exceeds limit",
            ),
            Self::Internal => return Failure::Internal.into_response(),
            Self::Auth(f) => return f.into_response(),
        };
        (
            status,
            Json(json!({"success":false,"message":message,"detail":message,"error_code":code})),
        )
            .into_response()
    }
}
#[derive(Deserialize, Default)]
struct Input {
    format: Option<String>,
    skip_existing: Option<bool>,
    strategy: Option<String>,
    action: Option<String>,
}
#[derive(Clone, Copy, PartialEq)]
enum Action {
    Posts,
    Markdown,
    Restore,
}
#[derive(Serialize)]
struct Report {
    success: bool,
    message: &'static str,
    created_count: usize,
    skipped_count: usize,
    error_count: usize,
    errors: Vec<&'static str>,
}
impl Report {
    fn failed(message: &'static str) -> Self {
        Self {
            success: false,
            message,
            created_count: 0,
            skipped_count: 0,
            error_count: 1,
            errors: vec![message],
        }
    }
}

async fn restore(
    State(s): State<App>,
    actor: Staff,
    headers: HeaderMap,
    Query(input): Query<Input>,
    file: Multipart,
) -> Result<Json<Report>> {
    execute(&s, actor, &headers, Action::Restore, input, file, false)
        .await
        .map(Json)
}
async fn posts(
    State(s): State<App>,
    actor: Staff,
    headers: HeaderMap,
    Query(input): Query<Input>,
    file: Multipart,
) -> Result<Json<Report>> {
    execute(&s, actor, &headers, Action::Posts, input, file, false)
        .await
        .map(Json)
}
async fn markdown(
    State(s): State<App>,
    actor: Staff,
    headers: HeaderMap,
    file: Multipart,
) -> Result<Json<Report>> {
    execute(
        &s,
        actor,
        &headers,
        Action::Markdown,
        Input::default(),
        file,
        false,
    )
    .await
    .map(Json)
}
fn multipart_error(error: axum::extract::multipart::MultipartError) -> Error {
    if error.status() == Status::PAYLOAD_TOO_LARGE {
        Error::Size
    } else {
        Error::Bad("Invalid multipart upload")
    }
}
async fn upload(mut form: Multipart, action: Action, confirm: bool) -> Result<Vec<u8>> {
    let mut result = None;
    let mut confirmed = false;
    while let Some(mut field) = form.next_field().await.map_err(multipart_error)? {
        if confirm && !confirmed && field.name() == Some("confirm") && field.file_name().is_none() {
            if field.bytes().await.map_err(multipart_error)? != "yes" {
                return Err(Error::Bad("Confirm the operation"));
            }
            confirmed = true;
            continue;
        }
        if field.name() != Some("file") || result.is_some() {
            return Err(Error::Bad("Expected a single file"));
        }
        let name = field.file_name().ok_or(Error::Bad("Missing filename"))?;
        let md = action == Action::Markdown;
        if name.len() > 200
            || name.starts_with('.')
            || name.contains(['/', '\\', ':'])
            || name.chars().any(char::is_control)
            || !(if md {
                name.ends_with(".md") || name.ends_with(".markdown")
            } else {
                name.ends_with(".zip")
            })
        {
            return Err(Error::Bad("Invalid filename or extension"));
        }
        let mut bytes = Vec::new();
        let max = if md { MD_LIMIT } else { MAX_BYTES };
        while let Some(chunk) = field.chunk().await.map_err(multipart_error)? {
            if bytes.len() + chunk.len() > max {
                return Err(Error::Size);
            }
            bytes.extend(chunk);
        }
        result = Some(bytes);
    }
    if confirm && !confirmed {
        return Err(Error::Bad("Confirm the operation"));
    }
    result.ok_or(Error::Bad("Missing file"))
}

async fn execute(
    s: &Service,
    actor: Staff,
    headers: &HeaderMap,
    action: Action,
    input: Input,
    file: Multipart,
    confirm: bool,
) -> Result<Report> {
    let restore = action == Action::Restore;
    let overwrite = match action {
        Action::Markdown => false,
        Action::Posts => {
            if input.format.as_deref().unwrap_or("json") != "json" {
                return Err(Error::Bad("Only JSON ZIP is supported"));
            }
            !input.skip_existing.unwrap_or(true)
        }
        Action::Restore => match input.strategy.as_deref().unwrap_or("skip_existing") {
            "overwrite" => true,
            "skip_existing" => false,
            _ => return Err(Error::Bad("Unknown restore strategy")),
        },
    };
    let bytes = upload(file, action, confirm).await?;
    let parsed = tokio::task::spawn_blocking(move || import::parse(&bytes, action))
        .await
        .map_err(|_| Error::Internal)??;
    let Some((package, inventory)) = parsed else {
        return Ok(Report::failed("Markdown requires frontmatter"));
    };
    let _guard = s.active_staff_lock(actor, headers).await?;
    let counts = match s
        .db
        .import_package(
            actor.id,
            actor.scope().is_some(),
            &package,
            overwrite,
            restore,
        )
        .await
    {
        Ok(v) => v,
        Err(e) => match e.downcast_ref::<db::Conflict>() {
            Some(db::Conflict::Foreign) => return Err(Failure::Denied.into()),
            Some(db::Conflict::Lifecycle) => {
                return Ok(Report::failed(
                    "Draft or publication conflict. No changes saved.",
                ));
            }
            None if e.is::<rosetta_database::UnknownTerm>() => {
                return Ok(Report::failed("Missing category or tag. No changes saved."));
            }
            None => return Err(Error::Internal),
        },
    };
    if counts.written + counts.terms > 0 {
        s.changed();
    }
    if action == Action::Markdown && counts.skipped != 0 {
        return Ok(Report::failed("Article already exists"));
    }
    Ok(Report {
        success: true,
        message: if restore {
            "Restored articles and taxonomy only. Other models skipped."
        } else {
            "Import complete"
        },
        created_count: counts.written + if restore { counts.terms } else { 0 },
        skipped_count: counts.skipped
            + if restore {
                counts.existing_terms + inventory
            } else {
                0
            },
        error_count: 0,
        errors: vec![],
    })
}

async fn page(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    actor: Staff,
) -> Result<Html<String>> {
    let counts = export::info_snapshot(&s, actor).await?.counts;
    Ok(Html(s.page(l).import_export(counts, None)))
}
async fn submit(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    actor: Staff,
    headers: HeaderMap,
    Query(input): Query<Input>,
    file: Multipart,
) -> Result<Response> {
    let action = match input.action.as_deref() {
        Some("posts") => Action::Posts,
        Some("markdown") => Action::Markdown,
        Some("restore") => Action::Restore,
        _ => return Err(Error::Bad("Unknown action")),
    };
    let (status, notice) = match execute(&s, actor, &headers, action, input, file, true).await {
        Ok(report) if report.success => (
            Status::OK,
            Notice::Done(report.created_count, report.skipped_count),
        ),
        Ok(_) => (Status::UNPROCESSABLE_ENTITY, Notice::Conflict),
        Err(Error::Bad(_)) => (Status::BAD_REQUEST, Notice::Invalid),
        Err(Error::Size) => (Status::PAYLOAD_TOO_LARGE, Notice::Size),
        Err(other) => return Err(other),
    };
    let counts = export::info_snapshot(&s, actor).await?.counts;
    Ok((status, Html(s.page(l).import_export(counts, Some(notice)))).into_response())
}

#[cfg(test)]
mod tests;
