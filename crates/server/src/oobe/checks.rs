use super::*;

/// Static demonstration data supplied by the embedding application via
/// Extension. No request field, URL, or environment variable enables it.
#[derive(Clone, Copy)]
pub struct Synthetic {
    pub postgres: Probe,
    pub node_available: bool,
}

#[derive(Clone, Copy)]
pub enum Probe {
    Ready,
    MissingDatabase,
    Rejected,
}

type Fixture = Option<Extension<Synthetic>>;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Input {
    pub admin_username: Option<String>,
    pub admin_email: Option<String>,
    pub admin_password: Option<String>,
    pub site_name: Option<String>,
    pub site_url: Option<String>,
    #[serde(alias = "db_type")]
    pub database_type: Engine,
    db_host: Option<String>,
    db_port: Option<u16>,
    db_name: Option<String>,
    db_path: Option<String>,
    db_user: Option<String>,
    db_password: Option<serde::de::IgnoredAny>,
    check_database: Option<bool>,
}

#[derive(Serialize)]
struct ResultItem {
    checked: bool,
    ok: bool,
    code: &'static str,
    message: &'static str,
    hint: Option<&'static str>,
    version: Option<&'static str>,
    synthetic: bool,
}

impl ResultItem {
    fn skipped(ok: bool, code: &'static str, message: &'static str) -> Self {
        Self {
            checked: false,
            ok,
            code,
            message,
            hint: None,
            version: None,
            synthetic: false,
        }
    }
}

impl Input {
    fn assess(&self, fixture: Fixture) -> ResultItem {
        if self.database_type == Engine::Sqlite {
            return ResultItem::skipped(true, "DB_SQLITE_NO_PROBE", "SQLite 无需预先连接");
        }
        // Never resolve or connect to the supplied host, including loopback.
        if !matches!(self.db_port.unwrap_or(5432), 5432 | 5433)
            || !matches!(
                self.db_host.as_deref().unwrap_or("localhost"),
                "localhost" | "127.0.0.1" | "::1"
            )
        {
            return ResultItem::skipped(
                false,
                "DB_TARGET_INVALID",
                "仅支持回环地址和端口 5432、5433",
            );
        }
        let Some(Extension(sample)) = fixture else {
            return ResultItem::skipped(false, "DB_PROBE_DISABLED", "未启用数据库探测");
        };
        let (ok, code, message) = match sample.postgres {
            Probe::Ready => (true, "DB_OK", "合成连接成功"),
            Probe::MissingDatabase => (true, "DB_NOT_EXIST", "合成数据库尚未创建"),
            Probe::Rejected => (false, "DB_AUTH_FAILED", "合成连接失败"),
        };
        ResultItem {
            checked: true,
            ok,
            code,
            message,
            hint: None,
            version: ok.then_some("fixture"),
            synthetic: true,
        }
    }

    fn test_response(&self, fixture: Fixture, legacy: bool) -> Response {
        if legacy && (self.db_password.is_some() || self.admin_password.is_some()) {
            return invalid("请使用 POST 请求体提交数据库参数");
        }
        let result = self.assess(fixture);
        if result.code == "DB_TARGET_INVALID" {
            return invalid(result.message);
        }
        let sqlite = self.database_type == Engine::Sqlite;
        let url = if sqlite {
            let file = self
                .db_path
                .as_deref()
                .filter(|value| !value.is_empty())
                .or(self.db_name.as_deref())
                .unwrap_or("rosetta.db");
            if file.is_empty()
                || file.starts_with('.')
                || file.len() > 128
                || !file
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
            {
                return invalid("仅接受 SQLite 文件名");
            }
            let suffix = if file.ends_with(".db") { "" } else { ".db" };
            Some(format!("sqlite+aiosqlite:///{file}{suffix}"))
        } else {
            None
        };
        let mut body = json!({"success":result.ok,"message":result.message,"database_url":url,
            "details":result.version.map(|version|json!({"version":version})),
            "synthetic":result.synthetic,"checked":result.checked});
        if !legacy {
            body["code"] = json!(if sqlite { "DB_OK" } else { result.code });
            body["hint"] = json!(result.hint);
        }
        Json(body).into_response()
    }
}

pub(super) async fn test(
    State(s): State<App>,
    fixture: Fixture,
    Json(input): Json<Input>,
) -> Result<Response> {
    pending(&s, |_| input.test_response(fixture, false)).await
}

pub(super) async fn legacy(
    State(s): State<App>,
    fixture: Fixture,
    Query(input): Query<Input>,
) -> Result<Response> {
    pending(&s, |_| input.test_response(fixture, true)).await
}

#[derive(Serialize)]
pub(super) struct Issue {
    field: &'static str,
    pub level: &'static str,
    pub code: &'static str,
    message: &'static str,
    hint: Option<&'static str>,
}

#[derive(Serialize)]
pub(super) struct Report {
    success: bool,
    pub ok: bool,
    pub issues: Vec<Issue>,
    database: ResultItem,
}

fn email_ok(email: &str) -> bool {
    email.split_once('@').is_some_and(|(local, domain)| {
        !local.is_empty()
            && !domain.contains('@')
            && domain
                .split_once('.')
                .is_some_and(|(a, b)| !a.is_empty() && !b.is_empty())
    }) && !email.chars().any(char::is_whitespace)
}

pub(super) fn review(input: &Input, fixture: Fixture) -> Report {
    let mut issues = Vec::new();
    let mut add = |field, level, code, message| {
        issues.push(Issue {
            field,
            level,
            code,
            message,
            hint: None,
        })
    };
    if let Some(name) = &input.admin_username
        && (!name.is_ascii() || !username_ok(name))
    {
        add(
            "admin_username",
            "error",
            "USERNAME_INVALID",
            "用户名需为 3–20 位英文字母、数字、下划线或短横线",
        );
    }
    if input.admin_email.as_deref().is_some_and(|e| !email_ok(e)) {
        add("admin_email", "error", "EMAIL_INVALID", "邮箱格式不正确");
    }
    if let Some(pw) = &input.admin_password {
        if pw.chars().count() < 12 {
            add(
                "admin_password",
                "error",
                "PASSWORD_TOO_SHORT",
                "本站密码至少 12 位",
            );
        } else if pw.chars().count() > 256
            || !pw.bytes().any(|c| c.is_ascii_lowercase())
            || !pw.bytes().any(|c| c.is_ascii_uppercase())
            || !pw.bytes().any(|c| c.is_ascii_digit())
        {
            add(
                "admin_password",
                "error",
                "PASSWORD_WEAK",
                "密码需含大小写字母和数字，最多 256 位",
            );
        }
    }
    if let Some(url) = &input.site_url {
        if url.trim().is_empty() {
            add("site_url", "error", "SITE_URL_EMPTY", "站点地址不能为空");
        } else if !site_url(url) {
            add(
                "site_url",
                "error",
                "SITE_URL_INVALID",
                "请使用不含凭证的 HTTP(S) 地址",
            );
        } else if url.trim().starts_with("http://") {
            add(
                "site_url",
                "warn",
                "SITE_URL_INSECURE",
                "生产环境请使用 HTTPS",
            );
        }
    }
    if let Some(name) = &input.site_name
        && !accounts::valid_text(name, 80)
    {
        add(
            "site_name",
            "error",
            if name.trim().is_empty() {
                "SITE_NAME_EMPTY"
            } else {
                "SITE_NAME_INVALID"
            },
            "站点名称应为 1–80 位",
        );
    }
    let skipped = ResultItem::skipped(true, "DB_SKIPPED", "未做连接探测");
    let database = if input.database_type == Engine::Sqlite {
        if input.db_name.as_deref() == Some("") && input.db_path.as_deref() == Some("") {
            add("database", "error", "DB_PATH_EMPTY", "数据库文件名不能为空");
        }
        input.assess(fixture)
    } else if input.check_database == Some(false) {
        skipped
    } else {
        let empty_user = input
            .db_user
            .as_deref()
            .unwrap_or_default()
            .trim()
            .is_empty();
        let empty_name = input
            .db_name
            .as_deref()
            .is_some_and(|v| v.trim().is_empty());
        if empty_user {
            add("database", "error", "DB_USER_EMPTY", "数据库用户名不能为空");
        }
        if empty_name {
            add("database", "error", "DB_NAME_EMPTY", "数据库名不能为空");
        }
        if empty_user || empty_name {
            skipped
        } else {
            let result = input.assess(fixture);
            if !result.ok || result.code == "DB_NOT_EXIST" {
                add(
                    "database",
                    if result.ok { "warn" } else { "error" },
                    result.code,
                    result.message,
                );
            }
            result
        }
    };
    Report {
        success: true,
        ok: issues.iter().all(|i| i.level != "error"),
        issues,
        database,
    }
}

pub(super) async fn preflight(fixture: Fixture, Json(input): Json<Input>) -> Json<Report> {
    Json(review(&input, fixture))
}

impl Input {
    pub(super) fn form(site_name: String, username: String, password: String, s: &Service) -> Self {
        Self {
            site_name: Some(site_name),
            admin_username: Some(username),
            admin_password: Some(password),
            site_url: Some(s.base.clone()),
            check_database: Some(false),
            database_type: if s.db.engine() == "SQLite" {
                Engine::Sqlite
            } else {
                Engine::Postgresql
            },
            ..Self::default()
        }
    }
}
