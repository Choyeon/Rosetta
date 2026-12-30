//! Offline plugin administration. No runtime, dynamic routes, filesystem access or transport.
use super::*;
use activities::{Body, Params};
use announcements::{Issue, now};
use rosetta_database::plugins::{Change, Manifest, Outcome, Plugin, Settings, Source};
use serde_json::Value;

mod catalog;
mod pages;
pub(super) use pages::routes;
mod writes;
use writes::*;

pub(super) fn api() -> Router<App> {
    Router::new()
        .route("/api/admin/plugins", get(list).post(install))
        .route("/api/admin/plugins/market", get(market))
        .route("/api/admin/plugins/menu-registry", get(menu))
        .route(
            "/api/admin/plugins/market/{slug}/install",
            post(market_install),
        )
        .route("/api/admin/plugins/scan", post(scan))
        .route("/api/admin/plugins/bulk", post(bulk))
        .route("/api/admin/plugins/{slug}", get(detail).delete(delete))
        .route(
            "/api/admin/plugins/{slug}/settings",
            get(settings).put(configure).patch(configure),
        )
        .route(
            "/api/admin/plugins/{slug}/status",
            axum::routing::patch(toggle),
        )
        .route("/api/admin/plugins/{slug}/activate", post(activate))
        .route("/api/admin/plugins/{slug}/deactivate", post(deactivate))
        .route("/api/admin/plugins/{slug}/upgrade", post(upgrade))
}

enum Error {
    Service(Issue),
    Api(Status, &'static str, &'static str),
}

type Check<T> = std::result::Result<T, Error>;
type Reply = Check<Json<Value>>;

impl From<Failure> for Error {
    fn from(e: Failure) -> Self {
        Self::Service(e.into())
    }
}
impl From<anyhow::Error> for Error {
    fn from(e: anyhow::Error) -> Self {
        Self::Service(e.into())
    }
}
impl From<Issue> for Error {
    fn from(e: Issue) -> Self {
        Self::Service(e)
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        match self {
            Self::Service(e) => e.into_response(),
            Self::Api(status, code, message) => (
                status,
                Json(json!({"success":false,"error_code":code,"message":message})),
            )
                .into_response(),
        }
    }
}

fn bad(code: &'static str, message: &'static str) -> Error {
    Error::Api(Status::BAD_REQUEST, code, message)
}
fn missing() -> Error {
    Error::Api(
        Status::NOT_FOUND,
        "PLUGIN_NOT_FOUND",
        "插件不存在或合成清单缺失",
    )
}
fn data(value: impl Serialize) -> Json<Value> {
    Json(json!({"success":true,"data":value}))
}
fn super_only(actor: Staff) -> Check<()> {
    if actor.scope().is_some() {
        return Err(Failure::Denied.into());
    }
    Ok(())
}

fn valid_slug(slug: &str) -> bool {
    (2..=49).contains(&slug.len())
        && slug.as_bytes()[0].is_ascii_lowercase()
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn newer(local: &str, db: &str) -> bool {
    if local.is_empty() || db.is_empty() || local == db {
        return false;
    }
    let parts = |s: &str| {
        s.split('.')
            .map(str::parse::<u64>)
            .collect::<std::result::Result<Vec<_>, _>>()
    };
    let (Ok(mut a), Ok(mut b)) = (parts(local), parts(db)) else {
        return true;
    };
    let n = a.len().max(b.len());
    a.resize(n, 0);
    b.resize(n, 0);
    a > b
}

fn available(row: &Plugin, local: &[Manifest]) -> bool {
    local
        .iter()
        .any(|m| m.slug == row.manifest.slug && newer(&m.version, &row.manifest.version))
}

fn output(p: &Plugin, include: bool, update: bool) -> Value {
    let m = &p.manifest;
    json!({"id":p.id,"name":m.name,"slug":m.slug,"version":m.version,"description":m.description,
        "author":null,"author_uri":null,"plugin_uri":null,"textdomain":null,"requires_rosetta":null,
        "settings_schema":m.settings_schema,"folder":m.slug,"install_path":null,"status":p.status,
        "manifest_version":"1.0","installed_at":p.installed_at,"activated_at":p.activated_at,
        "updated_at":p.updated_at,"created_at":p.installed_at,"error_message":null,
        "settings":include.then_some(&p.settings),"update_available":update})
}

async fn find(s: &Service, slug: &str) -> Check<Plugin> {
    s.db.plugins()
        .await?
        .into_iter()
        .find(|p| p.manifest.slug == slug)
        .ok_or_else(missing)
}

async fn filtered(s: &Service, q: &Params) -> Check<Vec<Plugin>> {
    let search = q
        .get("search")
        .map(|x| x.to_lowercase())
        .unwrap_or_default();
    let status = q
        .get("status")
        .filter(|v| matches!(v.as_str(), "active" | "installed" | "inactive" | "error"));
    let mut rows = s.db.plugins().await?;
    rows.retain(|p| {
        let m = &p.manifest;
        status.is_none_or(|v| *v == p.status)
            && [&m.name, &m.slug, &m.description]
                .iter()
                .any(|x| x.to_lowercase().contains(&search))
    });
    rows.sort_by(|a, b| {
        (a.status == "active", &a.manifest.name).cmp(&(b.status == "active", &b.manifest.name))
    });
    Ok(rows)
}

async fn list(State(s): State<App>, actor: Result<Staff>, Query(q): Query<Params>) -> Reply {
    actor?;
    let num = |key: &str, default: usize| {
        q.get(key)
            .map(|v| {
                v.parse::<usize>()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or_else(|| Issue::Field(format!("query.{key}")))
            })
            .transpose()
            .map(|v| v.unwrap_or(default))
    };
    let page = num("page", 1)?;
    let size = num("per_page", 20)?;
    if size > 100 {
        return Err(Issue::Field("query.per_page".into()).into());
    }
    let rows = filtered(&s, &q).await?;
    let total = rows.len();
    let local = catalog::local()?;
    let items: Vec<_> = rows
        .iter()
        .skip((page - 1).saturating_mul(size))
        .take(size)
        .map(|p| output(p, true, available(p, &local)))
        .collect();
    let pages = total.div_ceil(size);
    Ok(Json(
        json!({"success":true,"data":items,"total":total,"page":page,"per_page":size,"total_pages":pages,"has_next":page<pages}),
    ))
}

async fn detail(State(s): State<App>, actor: Result<Staff>, Path(slug): Path<String>) -> Reply {
    actor?;
    let p = find(&s, &slug).await?;
    Ok(data(output(&p, true, available(&p, &catalog::local()?))))
}

async fn settings(State(s): State<App>, actor: Result<Staff>, Path(slug): Path<String>) -> Reply {
    actor?;
    Ok(data(find(&s, &slug).await?.settings))
}

async fn market(actor: Result<Staff>, Query(q): Query<Params>) -> Reply {
    actor?;
    activities::flag(&q, "force")?;
    let index = catalog::index()?;
    Ok(data(
        json!({"index":index,"items":index["items"],"total":index["items"].as_array().map_or(0,Vec::len),"cached_at":null}),
    ))
}

async fn menu(State(s): State<App>, actor: Result<Staff>) -> Reply {
    actor?;
    let items: Vec<_> =
        s.db.plugins()
            .await?
            .into_iter()
            .filter(|p| p.status == "active")
            .filter_map(|p| {
                let mut item = p.manifest.admin_menu?;
                let slug = p.manifest.slug;
                item["admin_route_prefix"] = json!(format!("/api/admin/plugins/{slug}"));
                item["slug"] = json!(slug);
                Some(item)
            })
            .collect();
    Ok(data(json!({"items":items,"total":items.len()})))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plugins_versions_compare_numeric_segments_or_suffixes() {
        assert!(newer("1.10", "1.9.9"));
        assert!(!newer("1.0", "1.0.0"));
        assert!(!newer("1.2", "1.10"));
        assert!(newer("2.0-beta", "2.0"));
        assert!(!newer("", "1.0"));
    }
}
