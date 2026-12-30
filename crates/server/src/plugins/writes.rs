use super::*;
use axum::extract::FromRequest;

#[derive(Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(super) enum Action {
    Activate,
    Deactivate,
    Delete,
    Upgrade,
}

#[derive(Deserialize)]
struct Bulk {
    action: Action,
    slugs: Vec<String>,
}
#[derive(Deserialize)]
struct Config {
    settings: Settings,
}
#[derive(Deserialize)]
struct Toggle {
    enabled: bool,
}
#[derive(Deserialize)]
struct Remote {
    url: String,
    checksum_sha256: Option<String>,
    #[serde(default, rename = "allow_pre_release")]
    _allow_pre_release: bool,
}
#[derive(Deserialize, Default)]
struct Install {
    slug: Option<String>,
    source: Option<String>,
    remote: Option<Remote>,
}

fn decode<T: serde::de::DeserializeOwned>(input: Body) -> Check<T> {
    serde_json::from_value(activities::body(input)?).map_err(|_| Issue::Field("body".into()).into())
}

pub(super) async fn apply(s: &Service, actor: Staff, slug: &str, op: Change<'_>) -> Reply {
    let config = matches!(op, Change::Configure { .. });
    let package = matches!(op, Change::Install(..));
    let upgrade = matches!(op, Change::Upgrade(_));
    if !config {
        super_only(actor)?
    }
    let result = s.db.change_plugin(actor.id, slug, op, &now()?).await?;
    match result {
        Outcome::Active if package => Err(Error::Api(
            Status::CONFLICT,
            "PACKAGE_ALREADY_ACTIVE",
            "请先停用插件再覆盖",
        )),
        Outcome::Active => Err(Error::Api(
            Status::CONFLICT,
            "PLUGIN_ALREADY_ACTIVE",
            "请先停用插件再删除",
        )),
        Outcome::Missing => Err(missing()),
        Outcome::Unchanged(p) => Ok(Json(
            json!({"success":true,"message":"插件已处于目标状态","data":output(&p,false,false)}),
        )),
        Outcome::Deleted => {
            s.changed();
            Ok(Json(json!({"success":true,"message":"已删除"})))
        }
        Outcome::Saved(p) => {
            s.changed();
            if config {
                return Ok(data(p.settings));
            }
            let mut res = data(output(&p, upgrade, false));
            if upgrade {
                res.0["message"] = json!("已从合成清单重新同步元数据")
            }
            Ok(res)
        }
    }
}

pub(super) async fn run(s: &Service, actor: Staff, slug: &str, action: Action) -> Reply {
    let local = catalog::local()?;
    let change = match action {
        Action::Activate => Change::Enable(true),
        Action::Deactivate => Change::Enable(false),
        Action::Delete => Change::Delete,
        Action::Upgrade => Change::Upgrade(local.iter().find(|m| m.slug == slug)),
    };
    apply(s, actor, slug, change).await
}

macro_rules! lifecycle {
    ($name:ident,$action:ident) => {
        pub(super) async fn $name(
            State(s): State<App>,
            actor: Result<Staff>,
            h: HeaderMap,
            Path(slug): Path<String>,
        ) -> Reply {
            let actor = actor?;
            let _guard = s.active_staff_lock(actor, &h).await?;
            run(&s, actor, &slug, Action::$action).await
        }
    };
}
lifecycle!(activate, Activate);
lifecycle!(deactivate, Deactivate);
lifecycle!(delete, Delete);
lifecycle!(upgrade, Upgrade);

pub(super) async fn toggle(
    State(s): State<App>,
    actor: Result<Staff>,
    h: HeaderMap,
    Path(slug): Path<String>,
    input: Body,
) -> Reply {
    let actor = actor?;
    super_only(actor)?;
    let Toggle { enabled } = decode(input)?;
    let _guard = s.active_staff_lock(actor, &h).await?;
    apply(&s, actor, &slug, Change::Enable(enabled)).await
}

pub(super) async fn configure(
    State(s): State<App>,
    actor: Result<Staff>,
    h: HeaderMap,
    Path(slug): Path<String>,
    method: Method,
    input: Body,
) -> Reply {
    let actor = actor?;
    let Config { settings } = decode(input)?;
    let _guard = s.active_staff_lock(actor, &h).await?;
    apply(
        &s,
        actor,
        &slug,
        Change::Configure {
            values: settings,
            replace: method == Method::PUT,
        },
    )
    .await
}

pub(super) async fn batch(s: &Service, actor: Staff, action: Action, slugs: &[String]) -> Reply {
    super_only(actor)?;
    if slugs.len() > 100 {
        return Err(Issue::field("slugs").into());
    }
    let mut errors = Vec::new();
    for slug in slugs {
        match run(s, actor, slug, action).await {
            Ok(_) => {}
            Err(Error::Api(_, code, message)) => {
                errors.push(json!({"slug":slug,"error_code":code,"message":message}))
            }
            Err(e) => return Err(e),
        }
    }
    Ok(data(
        json!({"total":slugs.len(),"success":slugs.len()-errors.len(),"failed":errors.len(),"errors":(!errors.is_empty()).then_some(errors)}),
    ))
}

pub(super) async fn bulk(
    State(s): State<App>,
    actor: Result<Staff>,
    h: HeaderMap,
    input: Body,
) -> Reply {
    let actor = actor?;
    super_only(actor)?;
    let Bulk { action, slugs } = decode(input)?;
    let _guard = s.active_staff_lock(actor, &h).await?;
    batch(&s, actor, action, &slugs).await
}

pub(super) async fn reconcile(s: &Service, actor: Staff) -> Reply {
    let result =
        s.db.scan_plugins(actor.id, &catalog::local()?, &now()?)
            .await?;
    s.changed();
    Ok(Json(
        json!({"success":true,"message":format!("扫描完成，新增 {}，更新 {}",result.added,result.refreshed),"data":result}),
    ))
}

pub(super) async fn scan(State(s): State<App>, actor: Result<Staff>, h: HeaderMap) -> Reply {
    let actor = actor?;
    let _guard = s.active_staff_lock(actor, &h).await?;
    reconcile(&s, actor).await
}

pub(super) async fn register(s: &Service, actor: Staff, source: Source, m: &Manifest) -> Reply {
    super_only(actor)?;
    if source == Source::Local {
        let _ = reconcile(s, actor).await?;
        return Ok(data(output(&find(s, &m.slug).await?, false, false)));
    }
    apply(s, actor, &m.slug, Change::Install(m, source)).await
}

pub(super) fn local(slug: &str) -> Check<Manifest> {
    catalog::local()?
        .into_iter()
        .find(|m| m.slug == slug)
        .ok_or_else(missing)
}

pub(super) async fn market_install(
    State(s): State<App>,
    actor: Result<Staff>,
    h: HeaderMap,
    Path(slug): Path<String>,
) -> Reply {
    let actor = actor?;
    super_only(actor)?;
    let _guard = s.active_staff_lock(actor, &h).await?;
    register(&s, actor, Source::Remote, &catalog::market(&slug)?).await
}

fn invalid() -> Error {
    Error::Api(
        Status::UNPROCESSABLE_ENTITY,
        "PAYLOAD_INVALID",
        "JSON body 校验失败",
    )
}

fn parse_install(source: &str, raw: &[u8]) -> Check<(Source, Manifest)> {
    let body: Install = if raw.is_empty() {
        Install::default()
    } else {
        serde_json::from_slice(raw).map_err(|_| invalid())?
    };
    if body.slug.as_deref().is_some_and(|s| !valid_slug(s))
        || body
            .source
            .as_deref()
            .is_some_and(|s| !matches!(s, "local" | "remote" | "upload"))
    {
        return Err(invalid());
    }
    if source == "local" {
        let slug = body.slug.ok_or(Error::Api(
            Status::UNPROCESSABLE_ENTITY,
            "PLUGIN_SLUG_REQUIRED",
            "请提供 slug",
        ))?;
        return Ok((Source::Local, local(&slug)?));
    }
    let remote = body
        .remote
        .ok_or_else(|| bad("REMOTE_INFO_MISSING", "请提供 remote.url"))?;
    if !Url::parse(&remote.url).is_ok_and(|u| matches!(u.scheme(), "http" | "https"))
        || remote
            .checksum_sha256
            .as_ref()
            .is_some_and(|h| !(16..=64).contains(&h.len()))
    {
        return Err(invalid());
    }
    let m = catalog::remote(&remote.url, remote.checksum_sha256.as_deref())?;
    if body.slug.is_some_and(|s| s != m.slug) {
        return Err(bad("MANIFEST_INVALID", "清单标识不匹配"));
    }
    Ok((Source::Remote, m))
}

pub(super) async fn install(
    State(s): State<App>,
    actor: Result<Staff>,
    h: HeaderMap,
    Query(q): Query<Params>,
    req: Request,
) -> Reply {
    let actor = actor?;
    super_only(actor)?;
    let (source, m) = match q.get("source").map_or("local", String::as_str) {
        "upload" => (Source::Upload, catalog::upload(req, &s).await?),
        source @ ("local" | "remote") => {
            let bytes = Bytes::from_request(req, &s).await.map_err(|_| invalid())?;
            parse_install(source, &bytes)?
        }
        _ => return Err(Issue::Field("query.source".into()).into()),
    };
    let _guard = s.active_staff_lock(actor, &h).await?;
    register(&s, actor, source, &m).await
}
