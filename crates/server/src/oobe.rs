//! Compatibility endpoints for the offline parts of the setup wizard.
//! No command execution, filesystem configuration, or network probes.
use super::*;
use rosetta_database::oobe::{Admin, Draft, Engine, Site, Storage};
use serde_json::Value;

mod checks;
pub use checks::{Probe, Synthetic};
mod diagnostics;
pub use diagnostics::{Dependency, Diagnostics, Snapshot};
mod streams;
pub use streams::{Progress, Streams};

pub(super) fn api() -> Router<App> {
    Router::new()
        .route("/api/oobe/install/stream", get(streams::install))
        .route(
            "/api/oobe/install-dependencies/stream",
            get(streams::dependencies),
        )
        .route("/api/oobe/check", get(diagnostics::environment))
        .route("/api/oobe/system-info", get(diagnostics::system))
        .route("/api/oobe/dependencies", get(diagnostics::dependencies))
        .route(
            "/api/oobe/test-database",
            get(checks::legacy).post(checks::test),
        )
        .route("/api/oobe/preflight", post(checks::preflight))
        .route("/api/oobe/status", get(status))
        .route("/api/oobe/state", get(state))
        .route("/api/oobe/check-username", get(check_username))
        .route("/api/oobe/environment", post(environment))
        .route("/api/oobe/database-config", post(storage))
        .route("/api/oobe/site-config", post(site))
        .route("/api/oobe/admin-account", post(admin))
        .route("/api/oobe/reset", post(reset))
        .route("/api/oobe/install", post(disabled))
        .route("/api/oobe/install-dependencies", post(diagnostics::install))
        .layer(DefaultBodyLimit::max(16 * 1024))
}

fn error(status: Status, code: &str, message: &str) -> Response {
    (
        status,
        Json(json!({"success":false,"error_code":code,"message":message,"detail":message})),
    )
        .into_response()
}

fn invalid(message: &str) -> Response {
    error(Status::BAD_REQUEST, "INVALID_REQUEST", message)
}

fn completed() -> Response {
    error(
        Status::CONFLICT,
        "OOBE_ALREADY_COMPLETED",
        "OOBE 已完成，不可重复安装",
    )
}

fn unavailable() -> Response {
    error(Status::NOT_IMPLEMENTED, "OOBE_DISABLED", "未启用此操作")
}

async fn installed(s: &Service) -> Result<bool> {
    Ok(s.site.get().is_some() || s.db.oobe_complete().await?)
}

// Same writer lock as the original Rust setup form. Validate before mutating
// and never release a draft snapshot after observing a committed installation.
async fn pending(s: &Service, apply: impl FnOnce(&mut Draft) -> Response) -> Result<Response> {
    let _writer = s.writes.lock().await;
    if installed(s).await? {
        return Ok(completed());
    }
    let mut draft = s.setup_draft.lock().await;
    Ok(apply(&mut draft))
}

async fn status(State(s): State<App>) -> Result<Response> {
    let _writer = s.writes.lock().await;
    let done = installed(&s).await?;
    let state = if done {
        None
    } else {
        Some(s.setup_draft.lock().await.snapshot())
    };
    Ok(Json(
        json!({"success":true,"oobe_complete":done,"has_config":done,
        "config":null,"state":state}),
    )
    .into_response())
}

async fn state(State(s): State<App>) -> Result<Response> {
    pending(&s, |draft| {
        let mut state = draft.snapshot();
        state["success"] = json!(true);
        Json(state).into_response()
    })
    .await
}

async fn disabled(State(s): State<App>) -> Result<Response> {
    pending(&s, |_| unavailable()).await
}

fn username_ok(name: &str) -> bool {
    (3..=20).contains(&name.chars().count())
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-'))
        && name.chars().any(char::is_alphanumeric)
}

#[derive(Deserialize)]
struct Username {
    username: String,
}

async fn check_username(Query(q): Query<Username>) -> Json<Value> {
    if username_ok(&q.username) {
        Json(json!({"available":true,"message":null}))
    } else {
        Json(json!({"available":false,"message":"用户名需为 3–20 位字母、数字、下划线或短横线"}))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Environment {
    environment: String,
}

async fn environment(State(s): State<App>, Json(q): Json<Environment>) -> Result<Response> {
    pending(&s, |draft| {
        let production = match q.environment.as_str() {
            "production" => true,
            "development" => false,
            _ => return invalid("环境无效"),
        };
        draft.production = production;
        if let Some(config) = &mut draft.storage {
            config.db_type = if production {
                Engine::Postgresql
            } else {
                Engine::Sqlite
            };
        }
        Json(json!({"success":true,"environment":q.environment})).into_response()
    })
    .await
}

#[derive(Deserialize)]
struct StorageInput {
    #[serde(default)]
    db_type: Engine,
    db_port: Option<u16>,
    db_user: Option<String>,
    db_name: Option<String>,
    #[serde(default)]
    redis_enabled: bool,
}

async fn storage(State(s): State<App>, Json(q): Json<StorageInput>) -> Result<Response> {
    pending(&s, |draft| {
        if q.db_type == Engine::Postgresql
            && q.db_user.as_deref().unwrap_or_default().trim().is_empty()
        {
            return invalid("数据库用户名不能为空");
        }
        if q.db_name.is_some_and(|name| name.trim().is_empty()) {
            return invalid("数据库名不能为空");
        }
        let config = Storage {
            db_type: q.db_type,
            db_port: q.db_port.unwrap_or(5432),
            redis_enabled: q.redis_enabled,
        };
        draft.storage = Some(config);
        Json(json!({"success":true,"config":draft.storage})).into_response()
    })
    .await
}

fn site_url(raw: &str) -> bool {
    let raw = raw.trim();
    (raw.starts_with("https://") || raw.starts_with("http://"))
        && !raw.chars().any(|c| c.is_whitespace() || c.is_control())
        && Url::parse(raw).is_ok_and(|url| {
            url.has_host()
                && url.username().is_empty()
                && url.password().is_none()
                && url.fragment().is_none()
                && url.query().is_none()
        })
}

#[derive(Deserialize)]
struct SiteInput {
    site_name: Option<String>,
    site_url: Option<String>,
    site_email: Option<String>,
    enable_comments: Option<bool>,
    enable_registration: Option<bool>,
    enable_rss: Option<bool>,
}

async fn site(State(s): State<App>, Json(q): Json<SiteInput>) -> Result<Response> {
    pending(&s, |draft| {
        let name = q.site_name.as_deref().unwrap_or("Rosetta");
        let url = q.site_url.as_deref().unwrap_or(&s.base);
        if !accounts::valid_text(name, 80)
            || !site_url(url)
            || q.site_email
                .as_deref()
                .unwrap_or_default()
                .trim()
                .is_empty()
        {
            return invalid("站点名称、地址或邮箱无效");
        }
        draft.site = Some(Site {
            site_name: name.trim().to_owned(),
            site_url: url.trim().to_owned(),
            enable_comments: q.enable_comments.unwrap_or(true),
            enable_registration: q.enable_registration.unwrap_or(true),
            enable_rss: q.enable_rss.unwrap_or(true),
        });
        Json(json!({"success":true})).into_response()
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Account {
    username: String,
    nickname: Option<String>,
    email: String,
    password: String,
}

async fn admin(State(s): State<App>, Json(q): Json<Account>) -> Result<Response> {
    pending(&s, |draft| {
        let nickname = q
            .nickname
            .as_deref()
            .filter(|v| !v.is_empty())
            .unwrap_or(&q.username);
        if !username_ok(&q.username)
            || !(8..=256).contains(&q.password.chars().count())
            || !accounts::valid_text(nickname, 80)
            || q.email.trim().is_empty()
        {
            return invalid("管理员资料无效");
        }
        draft.admin = Some(Admin {
            nickname: nickname.to_owned(),
            username: q.username,
        });
        Json(json!({"success":true})).into_response()
    })
    .await
}

async fn reset(
    State(s): State<App>,
    headers: HeaderMap,
    streams: Option<Extension<Streams>>,
) -> Result<Response> {
    let _writer = s.writes.lock().await;
    if installed(&s).await? {
        if !s
            .current(&headers)
            .await
            .is_ok_and(|user| user.role == Role::SuperAdmin)
        {
            return Ok(error(
                Status::FORBIDDEN,
                "FORBIDDEN",
                "站点已安装，重置需要超级管理员权限",
            ));
        }
        return Ok(unavailable());
    }
    *s.setup_draft.lock().await = Draft::default();
    if let Some(Extension(streams)) = streams {
        streams.install.clear();
        streams.dependencies.clear();
    }
    Ok(Json(json!({"success":true,"scope":"draft"})).into_response())
}

pub(super) async fn page(State(s): State<App>, Extension(l): Extension<Lang>) -> Result<Response> {
    if s.site.get().is_some() {
        return Ok(accounts::setup(State(s), Extension(l)).await);
    }
    let _writer = s.writes.lock().await;
    if installed(&s).await? {
        return Ok(redirect(l, "/login"));
    }
    let draft = s.setup_draft.lock().await;
    let values = rosetta_web::oobe::Review {
        site_name: draft.site.as_ref().map_or("", |v| &v.site_name),
        username: draft.admin.as_ref().map_or("", |v| &v.username),
        has_draft: draft.production
            || draft.admin.is_some()
            || draft.site.is_some()
            || draft.storage.is_some(),
        ..Default::default()
    };
    Ok(Html(s.page(l).setup_review(s.db.engine(), values)).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Preview {
    site_name: String,
    username: String,
    password: String,
}

pub(super) async fn preview(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Form(form): Form<Preview>,
) -> Result<Response> {
    if installed(&s).await? {
        return Ok(redirect(l, "/login"));
    }
    let input = checks::Input::form(form.site_name, form.username, form.password, &s);
    let report = checks::review(&input, None);
    let errors = report
        .issues
        .iter()
        .filter_map(|i| (i.level == "error").then_some(i.code))
        .collect::<Vec<_>>();
    let values = rosetta_web::oobe::Review {
        site_name: input.site_name.as_deref().unwrap_or_default(),
        username: input.admin_username.as_deref().unwrap_or_default(),
        checked: true,
        errors: &errors,
        has_draft: false,
    };
    let status = if report.ok {
        Status::OK
    } else {
        Status::UNPROCESSABLE_ENTITY
    };
    Ok((status, Html(s.page(l).setup_review(s.db.engine(), values))).into_response())
}

pub(super) async fn discard(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    headers: HeaderMap,
    streams: Option<Extension<Streams>>,
) -> Result<Response> {
    let response = reset(State(s), headers, streams).await?;
    if response.status().is_success() {
        Ok(redirect(l, "/setup"))
    } else {
        Ok(response)
    }
}
