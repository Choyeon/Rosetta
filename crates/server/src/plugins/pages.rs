use super::*;
use rosetta_web::plugins::{PATH, Panel, RSS, UPLOAD};

pub(crate) fn routes(l: Lang) -> Router<App> {
    Router::new()
        .route(&l.path(PATH), get(index).post(submit))
        .route(&l.path(UPLOAD), post(upload))
        .route(&l.path(RSS), get(feed).post(save_feed))
        .route(&l.path("/admin/plugins/{slug}"), get(empty_host))
        .route(&l.path("/admin/plugins/{slug}/{*catchall}"), get(host))
}

async fn panel(
    s: &Service,
    l: Lang,
    actor: Staff,
    q: &Params,
    failed: Vec<String>,
) -> Check<Html<String>> {
    let local = catalog::local()?;
    let mut rows = Vec::new();
    for row in filtered(s, q).await? {
        let newer = available(&row, &local);
        let text = serde_json::to_string_pretty(&row.settings).map_err(|_| Failure::Internal)?;
        rows.push((row, text, newer));
    }
    Ok(Html(s.page(l).plugins(Panel {
        rows,
        owner: actor.scope().is_none(),
        search: q.get("search").cloned().unwrap_or_default(),
        status: q.get("status").cloned().unwrap_or_default(),
        failed,
        sample: catalog::ZIP,
        address: catalog::URL,
    })))
}

async fn index(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    actor: Staff,
    Query(q): Query<Params>,
) -> Check<Html<String>> {
    panel(&s, l, actor, &q, vec![]).await
}

fn action(value: &str) -> Check<Action> {
    serde_json::from_value(json!(value)).map_err(|_| Issue::field("action").into())
}

async fn submit(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    actor: Staff,
    h: HeaderMap,
    Form(form): Form<Params>,
) -> Check<Response> {
    let get = |key: &str| form.get(key).map_or("", String::as_str);
    let slug = get("slug");
    let _guard = s.active_staff_lock(actor, &h).await?;
    let op = get("action");
    if !matches!(op, "scan" | "patch") {
        super_only(actor)?
    }
    let result = match op {
        "scan" => reconcile(&s, actor).await?,
        "patch" => {
            let values =
                serde_json::from_str(get("settings")).map_err(|_| Issue::field("settings"))?;
            apply(
                &s,
                actor,
                slug,
                Change::Configure {
                    values,
                    replace: false,
                },
            )
            .await?
        }
        "local" => register(&s, actor, Source::Local, &local(slug)?).await?,
        "market" => register(&s, actor, Source::Remote, &catalog::market("offline-demo")?).await?,
        "remote" => {
            register(
                &s,
                actor,
                Source::Remote,
                &catalog::remote(
                    get("url"),
                    form.get("checksum")
                        .map(String::as_str)
                        .filter(|v| !v.is_empty()),
                )?,
            )
            .await?
        }
        "bulk" => {
            let slugs: Vec<_> = form
                .keys()
                .filter_map(|k| k.strip_prefix("item.").map(str::to_owned))
                .collect();
            if slugs.is_empty() {
                return Err(Issue::field("slugs").into());
            }
            batch(&s, actor, action(get("operation"))?, &slugs).await?
        }
        _ => run(&s, actor, slug, action(op)?).await?,
    };
    drop(_guard);
    if let Some(errors) = result.0["data"]["errors"].as_array() {
        let failed = errors
            .iter()
            .filter_map(|e| e["slug"].as_str().map(str::to_owned))
            .collect();
        return Ok(panel(&s, l, actor, &Params::new(), failed)
            .await?
            .into_response());
    }
    Ok(redirect(l, PATH))
}

async fn upload(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    actor: Staff,
    h: HeaderMap,
    req: Request,
) -> Check<Response> {
    super_only(actor)?;
    let m = catalog::upload(req, &s).await?;
    let _guard = s.active_staff_lock(actor, &h).await?;
    let _ = register(&s, actor, Source::Upload, &m).await?;
    Ok(redirect(l, PATH))
}

async fn empty_host(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    _: Staff,
    Path(slug): Path<String>,
) -> Check<Html<String>> {
    if !valid_slug(&slug) {
        return Err(missing());
    }
    Ok(Html(s.page(l).plugin_host(&slug, "", None)))
}

async fn host(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    _: Staff,
    Path((slug, tail)): Path<(String, String)>,
) -> Check<Html<String>> {
    if !valid_slug(&slug)
        || tail.split('/').any(|k| {
            k.is_empty()
                || !k
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
    {
        return Err(missing());
    }
    let settings = if tail == "settings" {
        let p = find(&s, &slug).await?;
        Some(serde_json::to_string_pretty(&p.settings).map_err(|_| Failure::Internal)?)
    } else {
        None
    };
    Ok(Html(s.page(l).plugin_host(&slug, &tail, settings)))
}

async fn feed(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    _: Staff,
) -> Check<Html<String>> {
    let row =
        s.db.plugins()
            .await?
            .into_iter()
            .find(|p| p.manifest.slug == "guestbook-rss");
    Ok(Html(s.page(l).plugin_feed(row)))
}

async fn save_feed(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    actor: Staff,
    h: HeaderMap,
    Form(form): Form<Params>,
) -> Check<Response> {
    let get = |key: &str| form.get(key).map_or("", String::as_str);
    let count = get("max_items")
        .parse::<u16>()
        .ok()
        .filter(|n| (1..=200).contains(n))
        .ok_or_else(|| Issue::field("max_items"))?;
    if get("feed_title").trim().is_empty()
        || !matches!(get("language"), "zh-CN" | "zh-TW" | "en-US" | "ja-JP")
    {
        return Err(Issue::field("settings").into());
    }
    let values = Settings::from_iter([
        ("feed_title".into(), json!(get("feed_title"))),
        ("feed_description".into(), json!(get("feed_description"))),
        ("max_items".into(), json!(count)),
        ("language".into(), json!(get("language"))),
        (
            "include_author_email".into(),
            json!(form.contains_key("include_author_email")),
        ),
    ]);
    let _guard = s.active_staff_lock(actor, &h).await?;
    let _ = apply(
        &s,
        actor,
        "guestbook-rss",
        Change::Configure {
            values,
            replace: true,
        },
    )
    .await?;
    Ok(redirect(l, RSS))
}
