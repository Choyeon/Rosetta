//! Offline theme inventory, Customizer and public metadata projection.
use super::*;
use activities::Params;
use catalog::Manifest;
use changes::{Command, save};
use rosetta_database::themes::{LIMIT, Theme};
use serde_json::Value;
mod catalog;
mod changes;
mod package;
mod pages;
pub(super) use pages::routes;

type Outcome<T> = std::result::Result<T, Issue>;
#[derive(Debug, Clone, Copy)]
enum Issue {
    Service(Failure),
    Domain(Status, &'static str),
}
fn invalid(code: &'static str) -> Issue {
    Issue::Domain(Status::UNPROCESSABLE_ENTITY, code)
}
fn bad(code: &'static str) -> Issue {
    Issue::Domain(Status::BAD_REQUEST, code)
}
fn conflict(code: &'static str) -> Issue {
    Issue::Domain(Status::CONFLICT, code)
}
const MISSING: Issue = Issue::Domain(Status::NOT_FOUND, "THEME_NOT_FOUND");

impl From<Failure> for Issue {
    fn from(e: Failure) -> Self {
        Self::Service(e)
    }
}
impl From<anyhow::Error> for Issue {
    fn from(e: anyhow::Error) -> Self {
        Self::Service(e.into())
    }
}
impl IntoResponse for Issue {
    fn into_response(self) -> Response {
        let (status, code) = match self {
            Self::Service(e) => return announcements::Issue::Service(e).into_response(),
            Self::Domain(status, code) => (status, code),
        };
        let message = match code {
            "THEME_NOT_FOUND" => "主题未安装或没有可用的本地清单",
            "MARKET_ITEM_NOT_FOUND" => "离线索引中没有该主题",
            "THEME_ALREADY_ACTIVE" => "请先切换到其他主题再删除",
            "PACKAGE_ALREADY_ACTIVE" => "不能覆盖当前激活的主题",
            "MODS_SCHEMA_VIOLATION" => "主题设置不符合字段约束",
            "THEME_DEPENDENCY" => "父主题缺失、被占用或存在循环依赖",
            "THEME_INCOMPATIBLE" => "主题版本不兼容",
            "REMOTE_URL_NOT_ALLOWED" => "只允许离线索引中的示例地址",
            "PACKAGE_CHECKSUM_MISMATCH" => "主题包校验值不匹配",
            "THEME_LIMIT" => "已达到主题数量上限",
            "THEME_SLUG_REQUIRED" => "请提供主题标识",
            "PACKAGE_TOO_LARGE" => "主题包超出大小限制",
            "PACKAGE_UPLOAD_FILE_REQUIRED" => "请提供名为 file 的 ZIP 文件",
            "MANIFEST_INVALID" => "无效或不支持的主题清单",
            "PACKAGE_ZIP_INVALID" => "仅支持包含清单和静态样式的未压缩 ZIP",
            _ => "主题请求参数无效",
        };
        (
            status,
            Json(json!({"success":false,"error_code":code,"message":message})),
        )
            .into_response()
    }
}

pub(super) fn api() -> Router<App> {
    Router::new()
        .route("/api/themes/active", get(active))
        .route("/api/admin/themes", get(list).post(install))
        .route("/api/admin/themes/market", get(market))
        .route("/api/admin/themes/market/{slug}/install", post(from_market))
        .route("/api/admin/themes/scan", post(scan))
        .route("/api/admin/themes/{slug}", get(detail).delete(remove))
        .route("/api/admin/themes/{slug}/activate", put(activate))
        .route("/api/admin/themes/{slug}/upgrade", post(upgrade))
        .route(
            "/api/admin/themes/{slug}/mods",
            get(mods).put(replace).patch(patch),
        )
        .layer(DefaultBodyLimit::max(32768))
}

fn ok(data: Value) -> Json<Value> {
    Json(json!({"success":true,"data":data}))
}
fn find<'a>(rows: &'a [Theme], slug: &str) -> Outcome<&'a Theme> {
    rows.iter().find(|r| r.slug == slug).ok_or(MISSING)
}
fn manifest(row: &Theme) -> Outcome<Manifest> {
    let m = Manifest::parse(row.manifest.as_bytes())?;
    if m.slug != row.slug {
        return Err(bad("MANIFEST_INVALID"));
    }
    Ok(m)
}
fn newer(m: &Manifest) -> bool {
    catalog::local()
        .iter()
        .any(|x| x.slug == m.slug && catalog::version(&x.version) > catalog::version(&m.version))
}
fn project(row: &Theme, public: bool) -> Outcome<Value> {
    let m = manifest(row)?;
    let active = row.active_slot.is_some();
    let mut result = json!({"slug":m.slug,"name":m.name,"version":m.version,"manifest_version":m.manifest_version,
        "description":m.description,"author":m.author_name,"theme_uri":null,"author_uri":null,"textdomain":null,
        "requires_rosetta":m.requires_rosetta,"parent_theme":m.parent_theme,"tags":m.tags,"screenshot_urls":m.screenshot_urls,
        "mods_schema":m.mods_schema,"mods":m.mods(&row.mods,None)?,"is_active":active,
        "status":if active{"active"}else{"installed"}});
    if !public {
        let staff = json!({"id":row.id,"folder":row.slug,"installed_at":row.installed_at,"created_at":row.installed_at,
            "updated_at":row.updated_at,"activated_at":row.activated_at,"error_message":null,"update_available":newer(&m)});
        result
            .as_object_mut()
            .unwrap()
            .extend(staff.as_object().unwrap().clone());
    }
    Ok(result)
}

async fn active(State(s): State<App>, Query(q): Query<Params>) -> Outcome<Json<Value>> {
    let preview = q.get("preview");
    if preview.is_some_and(|p| p.chars().count() > 80) {
        return Err(invalid("VALIDATION_ERROR"));
    }
    let rows = s.db.themes().await?;
    let selected = preview
        .and_then(|p| find(&rows, p).ok())
        .or_else(|| rows.iter().find(|t| t.active_slot.is_some()));
    match selected {
        Some(row) => Ok(ok(project(row, true)?)),
        None => Ok(Json(
            json!({"success":true,"data":null,"message":"未启用自定义主题"}),
        )),
    }
}

fn filtered(rows: Vec<Theme>, q: &Params) -> Outcome<Vec<(Theme, Manifest)>> {
    let search = q
        .get("search")
        .map(|s| s.to_lowercase())
        .unwrap_or_default();
    let mut items = Vec::new();
    for r in rows {
        if match q.get("status").map(String::as_str) {
            Some("active") => r.active_slot.is_none(),
            Some("inactive") => r.active_slot.is_some(),
            Some("error") => true,
            _ => false,
        } {
            continue;
        }
        let m = manifest(&r)?;
        if [&m.name, &m.slug, m.description.as_ref().unwrap_or(&m.name)]
            .iter()
            .any(|t| t.to_lowercase().contains(&search))
        {
            items.push((r, m));
        }
    }
    items.sort_by(|(a, x), (b, y)| b.active_slot.cmp(&a.active_slot).then(x.name.cmp(&y.name)));
    Ok(items)
}

async fn list(
    State(s): State<App>,
    actor: Result<Staff>,
    Query(q): Query<Params>,
) -> Outcome<Json<Value>> {
    actor?;
    let number = |key: &str, d: usize| {
        q.get(key)
            .map_or(Some(d), |n| n.parse::<usize>().ok())
            .filter(|&n| n > 0)
            .ok_or(invalid("VALIDATION_ERROR"))
    };
    let page = number("page", 1)?;
    let size = number("per_page", 50)?;
    if size > 200 {
        return Err(invalid("VALIDATION_ERROR"));
    }
    let items = filtered(s.db.themes().await?, &q)?;
    let total = items.len();
    let pages = total.div_ceil(size);
    let data = items
        .iter()
        .skip((page - 1).saturating_mul(size))
        .take(size)
        .map(|(r, _)| project(r, false))
        .collect::<Outcome<Vec<_>>>()?;
    Ok(Json(
        json!({"success":true,"data":data,"page":page,"per_page":size,"total":total,"total_pages":pages,"has_next":page<pages}),
    ))
}

async fn detail(
    State(s): State<App>,
    actor: Result<Staff>,
    Path(slug): Path<String>,
) -> Outcome<Json<Value>> {
    actor?;
    Ok(ok(project(find(&s.db.themes().await?, &slug)?, false)?))
}
async fn mods(
    State(s): State<App>,
    actor: Result<Staff>,
    Path(slug): Path<String>,
) -> Outcome<Json<Value>> {
    actor?;
    let rows = s.db.themes().await?;
    let r = find(&rows, &slug)?;
    let m = manifest(r)?;
    Ok(ok(
        json!({"mods_schema":m.mods_schema,"mods":m.mods(&r.mods,None)?}),
    ))
}

async fn market(actor: Result<Staff>, Query(q): Query<Params>) -> Outcome<Json<Value>> {
    actor?;
    activities::flag(&q, "force").map_err(|_| invalid("VALIDATION_ERROR"))?;
    let items = catalog::market()
        .iter()
        .map(|m| {
            json!({"slug":m.slug,"name":m.name,"version":m.version,
        "description":m.description,"author":m.author_name,"zip_url":package::url(m),
        "checksum_sha256":package::digest(&package::fixture(m))})
        })
        .collect::<Vec<_>>();
    Ok(ok(
        json!({"items":items,"total":items.len(),"index":{"items":items,"offline":true},"cached_at":null}),
    ))
}

async fn install(
    State(s): State<App>,
    actor: Result<Staff>,
    h: HeaderMap,
    Query(q): Query<Params>,
    request: Request,
) -> Outcome<Json<Value>> {
    let actor = actor?;
    let cmd = match q.get("source").map(String::as_str).unwrap_or("local") {
        "upload" => Command::Install(Box::new(package::upload(request, &s).await?), "upload"),
        source @ ("local" | "remote") => {
            let bytes = axum::body::to_bytes(request.into_body(), 16384)
                .await
                .map_err(|_| bad("PACKAGE_TOO_LARGE"))?;
            let payload: Value = if bytes.is_empty() {
                json!({})
            } else {
                serde_json::from_slice(&bytes).map_err(|_| invalid("PAYLOAD_INVALID"))?
            };
            if !payload.is_object() {
                return Err(invalid("PAYLOAD_INVALID"));
            }
            if source == "local" {
                let slug = payload
                    .get("slug")
                    .and_then(Value::as_str)
                    .ok_or(invalid("THEME_SLUG_REQUIRED"))?;
                if !catalog::slug(slug) {
                    return Err(invalid("PAYLOAD_INVALID"));
                }
                Command::Local(slug.to_owned())
            } else {
                let m = package::remote(&payload["remote"])?;
                if payload.get("slug").is_some_and(|v| v != &m.slug) {
                    return Err(bad("MANIFEST_INVALID"));
                }
                Command::Install(Box::new(m), "market")
            }
        }
        _ => return Err(bad("INVALID_INSTALL_SOURCE")),
    };
    save(&s, actor, &h, cmd).await
}
async fn scan(State(s): State<App>, actor: Result<Staff>, h: HeaderMap) -> Outcome<Json<Value>> {
    save(&s, actor?, &h, Command::Scan).await
}
async fn from_market(
    State(s): State<App>,
    actor: Result<Staff>,
    h: HeaderMap,
    Path(slug): Path<String>,
) -> Outcome<Json<Value>> {
    save(&s, actor?, &h, Command::Market(slug)).await
}
async fn activate(
    State(s): State<App>,
    actor: Result<Staff>,
    h: HeaderMap,
    Path(slug): Path<String>,
) -> Outcome<Json<Value>> {
    save(&s, actor?, &h, Command::Activate(slug)).await
}
async fn upgrade(
    State(s): State<App>,
    actor: Result<Staff>,
    h: HeaderMap,
    Path(slug): Path<String>,
) -> Outcome<Json<Value>> {
    save(&s, actor?, &h, Command::Upgrade(slug)).await
}
async fn remove(
    State(s): State<App>,
    actor: Result<Staff>,
    h: HeaderMap,
    Path(slug): Path<String>,
) -> Outcome<Json<Value>> {
    save(&s, actor?, &h, Command::Remove(slug)).await
}
fn change(slug: String, body: activities::Body, replace: bool) -> Outcome<Command> {
    let Json(mut data) = body.map_err(|_| invalid("THEME_MODS_INVALID"))?;
    if !data["mods"].is_object() {
        return Err(invalid("THEME_MODS_INVALID"));
    }
    Ok(Command::Mods(slug, data["mods"].take(), replace))
}
async fn patch(
    State(s): State<App>,
    actor: Result<Staff>,
    h: HeaderMap,
    Path(slug): Path<String>,
    body: activities::Body,
) -> Outcome<Json<Value>> {
    save(&s, actor?, &h, change(slug, body, false)?).await
}
async fn replace(
    State(s): State<App>,
    actor: Result<Staff>,
    h: HeaderMap,
    Path(slug): Path<String>,
    body: activities::Body,
) -> Outcome<Json<Value>> {
    save(&s, actor?, &h, change(slug, body, true)?).await
}
