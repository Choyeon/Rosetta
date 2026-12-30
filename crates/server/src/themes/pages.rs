use super::*;
use rosetta_web::themes::{Card, PATH, Panel};

pub(crate) fn routes(l: Lang) -> Router<App> {
    Router::new()
        .route(&l.path(PATH), get(index).post(submit))
        .layer(DefaultBodyLimit::max(32768))
}

async fn render(
    s: &Service,
    l: Lang,
    q: &Params,
    error: Option<&'static str>,
) -> Outcome<Response> {
    let mut items = Vec::new();
    for (row, m) in filtered(s.db.themes().await?, q)? {
        let settings = m.mods(&row.mods, None)?;
        let color = |key: &str| {
            settings
                .get(key)
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        items.push(Card {
            active: row.active_slot.is_some(),
            update: newer(&m),
            slug: m.slug,
            name: m.name,
            version: m.version,
            description: m.description.unwrap_or_default(),
            accent: color("accent_color"),
            primary: color("primary_color"),
            width: settings["layout_width"].as_i64(),
            settings: serde_json::to_string_pretty(&settings).map_err(|_| Failure::Internal)?,
        });
    }
    let market = catalog::market()
        .into_iter()
        .map(|m| (m.slug, m.name, m.version))
        .collect();
    let html = s.page(l).themes(Panel {
        items,
        market,
        error,
        search: q.get("search").cloned().unwrap_or_default(),
        status: q.get("status").cloned().unwrap_or_default(),
    });
    Ok((
        if error.is_some() {
            Status::UNPROCESSABLE_ENTITY
        } else {
            Status::OK
        },
        Html(html),
    )
        .into_response())
}

async fn index(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    _: Staff,
    Query(q): Query<Params>,
) -> Outcome<Response> {
    if let Some(slug) = q.get("export") {
        let rows = s.db.themes().await?;
        let r = find(&rows, slug)?;
        let settings = manifest(r)?.mods(&r.mods, None)?;
        return Ok((
            [
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"theme-mods.json\"",
                ),
                (header::CACHE_CONTROL, "no-store"),
            ],
            Json(settings),
        )
            .into_response());
    }
    render(&s, l, &q, None).await
}

fn command(form: &Params) -> Outcome<Command> {
    let slug = form.get("slug").cloned().unwrap_or_default();
    let invalid_form = invalid("VALIDATION_ERROR");
    Ok(match form.get("action").map(String::as_str) {
        Some("scan") => Command::Scan,
        Some("market") => Command::Market(slug),
        Some("activate") => Command::Activate(slug),
        Some("upgrade") => Command::Upgrade(slug),
        Some("delete") if form.get("confirm").is_some_and(|s| s == "on") => Command::Remove(slug),
        Some("reset") => Command::Mods(slug, json!({}), true),
        Some("import") => {
            let raw = form
                .get("settings")
                .filter(|s| s.len() <= 8192)
                .ok_or(invalid_form)?;
            let values: Value = serde_json::from_str(raw).map_err(|_| invalid_form)?;
            if !values.is_object() {
                return Err(invalid_form);
            }
            Command::Mods(slug, values, true)
        }
        Some("save") => {
            let mut patch = json!({});
            for key in ["primary_color", "accent_color"] {
                if let Some(v) = form.get(key) {
                    patch[key] = json!(v);
                }
            }
            if let Some(width) = form.get("layout_width") {
                patch["layout_width"] = json!(width.parse::<i64>().map_err(|_| invalid_form)?);
            }
            Command::Mods(slug, patch, false)
        }
        _ => return Err(invalid_form),
    })
}

async fn submit(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    actor: Staff,
    h: HeaderMap,
    Query(q): Query<Params>,
    Form(form): Form<Params>,
) -> Outcome<Response> {
    let result = match command(&form) {
        Ok(cmd) => save(&s, actor, &h, cmd).await,
        Err(e) => Err(e),
    };
    match result {
        Ok(_) => Ok(Redirect::to(&l.path(PATH)).into_response()),
        Err(Issue::Domain(_, code)) => render(&s, l, &q, Some(code)).await,
        Err(e) => Err(e),
    }
}
