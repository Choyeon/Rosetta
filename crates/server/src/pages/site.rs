use super::*;
use rosetta_web::pages::site::{Control, SEO, SETTINGS, fields};
use serde_json::Value;

pub(super) fn routes(l: Lang) -> Router<App> {
    Router::new()
        .route(&l.path(SETTINGS), get(show).post(save))
        .route(&l.path(SEO), get(report).post(refresh))
}

#[derive(Deserialize)]
struct Section {
    group: Option<String>,
    saved: Option<String>,
}

impl Section {
    fn group(&self) -> &str {
        self.group.as_deref().unwrap_or("basic")
    }
}

async fn render(
    s: App,
    actor: Staff,
    l: Lang,
    headers: HeaderMap,
    section: Section,
    status: Status,
) -> Result<Response> {
    let group = section.group();
    if fields(group).is_empty() {
        return Ok(public::not_found(&s, l));
    }
    let Json(source) =
        seo::config::group(State(s.clone()), actor, headers, Path(group.to_owned())).await?;
    let values = fields(group)
        .iter()
        .map(|(key, _, _)| {
            let value = &source["data"][key];
            match value {
                Value::String(v) => v.clone(),
                Value::Bool(_) | Value::Number(_) => value.to_string(),
                _ => String::new(),
            }
        })
        .collect::<Vec<_>>();
    let saved = section.saved.as_deref().filter(|_| status == Status::OK);
    let html = s
        .page(l)
        .site_settings(group, &values, saved, status != Status::OK);
    Ok((status, Html(html)).into_response())
}

async fn show(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    headers: HeaderMap,
    Query(section): Query<Section>,
) -> Result<Response> {
    render(s, actor, l, headers, section, Status::OK).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    key: String,
    value: String,
}

impl Edit {
    fn parse(&self, group: &str) -> Option<Value> {
        let &(_, kind, _) = fields(group)
            .iter()
            .find(|(name, _, _)| *name == self.key)?;
        match kind {
            Control::Flag => self.value.parse::<bool>().ok().map(Value::from),
            Control::Length => self.value.parse::<u64>().ok().map(Value::from),
            Control::Text | Control::Long => Some(Value::String(self.value.replace("\r\n", "\n"))),
        }
    }
}

async fn save(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    headers: HeaderMap,
    Query(section): Query<Section>,
    Form(edit): Form<Edit>,
) -> Result<Response> {
    let group = section.group();
    let Some(value) = edit.parse(group) else {
        return render(s, actor, l, headers, section, Status::UNPROCESSABLE_ENTITY).await;
    };
    let status = match seo::config::patch(
        State(s.clone()),
        actor,
        headers.clone(),
        Path(group.to_owned()),
        Json(json!({(edit.key.as_str()):value})),
    )
    .await
    {
        Ok(response) if response.status().is_success() => {
            return Ok(Redirect::to(&l.path(&format!(
                "{SETTINGS}?group={group}&saved={}#{}",
                edit.key, edit.key
            )))
            .into_response());
        }
        Ok(response) => response.status(),
        Err(Failure::Invalid) => Status::UNPROCESSABLE_ENTITY,
        Err(e) => return Err(e),
    };
    render(s, actor, l, headers, section, status).await
}

#[derive(Deserialize)]
struct ReportQuery {
    page: Option<u32>,
    refreshed: Option<bool>,
}

async fn report(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    headers: HeaderMap,
    Query(q): Query<ReportQuery>,
) -> Result<Response> {
    let page = q.page.unwrap_or(1);
    if page == 0 {
        return Ok(public::not_found(&s, l));
    }
    let scores = s.db.seo_scores(i64::from(page), 20).await?;
    if page > 1 && scores.items.is_empty() {
        return Ok(Redirect::to(&l.path(SEO)).into_response());
    }
    // The sitemap handler also rechecks staff access after both scans.
    let Json(check) = seo::sitemap_check(State(s.clone()), actor, headers).await?;
    Ok(Html(
        s.page(l)
            .seo_report(&scores, &check.data, q.refreshed == Some(true)),
    )
    .into_response())
}

#[derive(Deserialize)]
struct Confirm {
    confirm: String,
}

async fn refresh(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    headers: HeaderMap,
    Form(form): Form<Confirm>,
) -> Result<Response> {
    if form.confirm != "yes" {
        return Err(Failure::Invalid);
    }
    s.refresh_sitemaps(actor, &headers).await?;
    Ok(Redirect::to(&l.path(&format!("{SEO}?refreshed=true"))).into_response())
}
