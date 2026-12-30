//! Article series API and native HTML pages.

use super::*;
use rosetta_database::{Series, SeriesInput};
use rosetta_web::SeriesForm;
use std::collections::HashMap;

pub(super) fn routes(l: Lang) -> Router<App> {
    Router::new()
        .route(&l.path("/series"), get(page))
        .route(&l.path("/series/{slug}"), get(detail_page))
        .route(
            &l.path("/admin/content/series"),
            get(manage).post(create_form),
        )
        .route(
            &l.path("/admin/content/series/{id}/edit"),
            get(edit_form).post(update_form),
        )
        .route(
            &l.path("/admin/content/series/{id}/delete"),
            post(delete_form),
        )
        .route(
            &l.path("/admin/content/series/{id}/toggle"),
            post(toggle_form),
        )
}

pub(super) fn api() -> Router<App> {
    Router::new()
        .route("/api/series", get(public_list))
        .route("/api/series/{slug}", get(public_detail))
        .route("/api/v1/series", get(public_list))
        .route("/api/v1/series/{slug}", get(public_detail))
        .route("/api/admin/series", get(admin_list).post(create))
        .route("/api/v1/admin/series", get(admin_list).post(create))
        .route("/api/admin/series/{id}", put(update).delete(remove))
        .route("/api/v1/admin/series/{id}", put(update).delete(remove))
        .route("/api/admin/series/{id}/toggle", put(toggle))
        .route("/api/v1/admin/series/{id}/toggle", put(toggle))
        .route("/api/post_series/complete", post(complete))
        .route("/api/v1/post_series/complete", post(complete))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SeriesPayload {
    title: Localized,
    #[serde(default)]
    description: Option<Localized>,
    slug: String,
    #[serde(default)]
    cover_image: Option<String>,
    #[serde(default = "active")]
    is_active: bool,
    #[serde(default)]
    sort_order: i64,
}

fn active() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Localized {
    Text(String),
    Languages(HashMap<String, String>),
}
impl Localized {
    fn values(self) -> HashMap<String, String> {
        match self {
            Self::Text(value) => HashMap::from([("zh".to_owned(), value)]),
            Self::Languages(map) => map,
        }
    }
}

fn supplied<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SeriesPatch {
    title: Option<HashMap<String, String>>,
    #[serde(default, deserialize_with = "supplied")]
    description: Option<Option<HashMap<String, String>>>,
    slug: Option<String>,
    #[serde(default, deserialize_with = "supplied")]
    cover_image: Option<Option<String>>,
    is_active: Option<bool>,
    sort_order: Option<i64>,
}

#[derive(Deserialize)]
struct CompleteInput {
    query: String,
}

#[derive(Deserialize)]
struct NativeSeriesForm {
    title: String,
    #[serde(default)]
    title_en: String,
    #[serde(default)]
    title_ja: String,
    #[serde(default)]
    title_zh_hant: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    description_en: String,
    #[serde(default)]
    description_ja: String,
    #[serde(default)]
    description_zh_hant: String,
    slug: String,
    #[serde(default)]
    cover_image: String,
    #[serde(default)]
    is_active: Option<String>,
    #[serde(default)]
    sort_order: i64,
}

fn text(values: &HashMap<String, String>, key: &str) -> String {
    values
        .get(key)
        .map_or_else(String::new, |value| value.trim().to_owned())
}

fn optional_text(values: Option<&HashMap<String, String>>, key: &str) -> Option<String> {
    let value = values
        .and_then(|values| values.get(key))
        .map(|value| value.trim().to_owned());
    value.filter(|value| !value.is_empty())
}

fn input(payload: SeriesPayload) -> SeriesInput {
    let title = payload.title.values();
    let description = payload.description.map(Localized::values);
    SeriesInput {
        title: text(&title, "zh"),
        title_en: text(&title, "en"),
        title_ja: text(&title, "ja"),
        title_zh_hant: text(&title, "zh_Hant"),
        description: optional_text(description.as_ref(), "zh"),
        description_en: optional_text(description.as_ref(), "en"),
        description_ja: optional_text(description.as_ref(), "ja"),
        description_zh_hant: optional_text(description.as_ref(), "zh_Hant"),
        slug: payload.slug.trim().to_owned(),
        cover_image: payload.cover_image.filter(|value| !value.trim().is_empty()),
        is_active: payload.is_active,
        sort_order: payload.sort_order,
    }
}

fn patch(current: &Series, payload: SeriesPatch) -> SeriesInput {
    let mut title = HashMap::new();
    title.insert("zh".into(), current.title.clone());
    title.insert("en".into(), current.title_en.clone());
    title.insert("ja".into(), current.title_ja.clone());
    title.insert("zh_Hant".into(), current.title_zh_hant.clone());
    if let Some(values) = payload.title {
        title.extend(values);
    }
    let mut descriptions = HashMap::new();
    for (key, value) in [
        ("zh", &current.description),
        ("en", &current.description_en),
        ("ja", &current.description_ja),
        ("zh_Hant", &current.description_zh_hant),
    ] {
        if let Some(value) = value {
            descriptions.insert(key.to_owned(), value.clone());
        }
    }
    if let Some(values) = payload.description {
        if let Some(changes) = values {
            descriptions.extend(changes)
        } else {
            descriptions.clear()
        }
    }
    SeriesInput {
        title: text(&title, "zh"),
        title_en: text(&title, "en"),
        title_ja: text(&title, "ja"),
        title_zh_hant: text(&title, "zh_Hant"),
        description: optional_text(Some(&descriptions), "zh"),
        description_en: optional_text(Some(&descriptions), "en"),
        description_ja: optional_text(Some(&descriptions), "ja"),
        description_zh_hant: optional_text(Some(&descriptions), "zh_Hant"),
        slug: payload.slug.unwrap_or_else(|| current.slug.clone()),
        cover_image: payload
            .cover_image
            .unwrap_or_else(|| current.cover_image.clone())
            .filter(|s| !s.trim().is_empty()),
        is_active: payload.is_active.unwrap_or(current.is_active),
        sort_order: payload.sort_order.unwrap_or(current.sort_order),
    }
}

fn valid(input: &SeriesInput) -> bool {
    (1..=100).contains(&input.slug.chars().count())
        && input.slug.chars().all(|ch| {
            ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '_' | '-' | '一'..='鿿')
        })
        && input.cover_image.as_deref().is_none_or(|value| {
            value.chars().count() <= 500
                && !value
                    .chars()
                    .any(|c| c.is_control() || matches!(c, '<' | '>' | '\\'))
                && ((value.starts_with('/') && !value.starts_with("//"))
                    || value.starts_with("https://")
                    || value.starts_with("http://"))
        })
        && [
            &input.description,
            &input.description_en,
            &input.description_ja,
            &input.description_zh_hant,
        ]
        .into_iter()
        .flatten()
        .all(|s| s.chars().count() <= 5000 && !s.contains(['<', '>', '\0']))
        && !input.title.is_empty()
        && input.sort_order >= 0
        && [
            &input.title,
            &input.title_en,
            &input.title_ja,
            &input.title_zh_hant,
        ]
        .into_iter()
        .all(|value| {
            value.chars().count() <= 200
                && !value.chars().any(char::is_control)
                && !value.contains(['<', '>'])
        })
}

fn dict(series: &Series, title: bool) -> serde_json::Value {
    if title {
        json!({"zh":series.title,"en":series.title_en,"ja":series.title_ja,"zh_Hant":series.title_zh_hant})
    } else {
        let entries = [
            ("zh", &series.description),
            ("en", &series.description_en),
            ("ja", &series.description_ja),
            ("zh_Hant", &series.description_zh_hant),
        ];
        let values = entries
            .into_iter()
            .filter_map(|(key, value)| value.as_ref().map(|v| (key, v)))
            .collect::<HashMap<_, _>>();
        if values.is_empty() {
            serde_json::Value::Null
        } else {
            json!(values)
        }
    }
}

fn response(series: &Series, count: i64) -> serde_json::Value {
    json!({"id":series.id,"title":dict(series,true),"description":dict(series,false),"slug":series.slug,
        "cover_image":series.cover_image,"is_active":series.is_active,"sort_order":series.sort_order,
        "created_at":series.created_at,"updated_at":series.updated_at,"post_count":count})
}

async fn public_list(State(s): State<App>) -> Result<Json<serde_json::Value>> {
    let rows = s.db.series_list(true).await?;
    Ok(Json(serde_json::Value::Array(
        rows.iter()
            .map(|row| response(&row.series, row.post_count))
            .collect(),
    )))
}

async fn public_detail(State(s): State<App>, Path(slug): Path<String>) -> Result<Response> {
    let Some(series) = s.db.series(&slug, true).await? else {
        return Err(Failure::Missing);
    };
    let posts = s.db.series_chapters(series.id, true).await?;
    let posts:Vec<_>=posts.into_iter().map(|p|json!({
        "id":p.id,"title":{"zh":p.title},"slug":p.slug,"cover_image":p.cover_image,
        "series_order":p.series_order,"views":p.views,"published_at":format!("{}Z",p.published_at.replace(' ', "T")),
        "reading_time":(p.word_count.saturating_add(299)/300).max(1),
        "has_audio":false,"has_video":false,"has_embed":false,"is_password_protected":false
    })).collect();
    Ok(Json(json!({"id":series.id,"title":dict(&series,true),"description":dict(&series,false),"slug":series.slug,
        "cover_image":series.cover_image,"sort_order":series.sort_order,"created_at":series.created_at,
        "updated_at":series.updated_at,"post_count":posts.len(),"posts":posts})).into_response())
}

#[derive(Deserialize)]
struct ListFilter {
    is_active: Option<bool>,
}

async fn admin_list(
    State(s): State<App>,
    _actor: Staff,
    Query(filter): Query<ListFilter>,
) -> Result<Json<serde_json::Value>> {
    let mut rows = s.db.series_list(false).await?;
    rows.retain(|r| {
        filter
            .is_active
            .is_none_or(|active| r.series.is_active == active)
    });
    Ok(Json(serde_json::Value::Array(
        rows.iter()
            .map(|row| response(&row.series, row.post_count))
            .collect(),
    )))
}

async fn create(
    State(s): State<App>,
    actor: Staff,
    Json(payload): Json<SeriesPayload>,
) -> Result<Response> {
    let _guard = s.staff_lock(actor, None).await?;
    let value = input(payload);
    if !valid(&value) {
        return Err(Failure::Invalid);
    }
    let Some(series) = s.db.create_series(&value).await? else {
        return Err(Failure::DuplicateSeries);
    };
    s.changed();
    Ok((Status::CREATED, Json(response(&series, 0))).into_response())
}

fn id(value: String) -> Result<i64> {
    value.parse().map_err(|_| Failure::Invalid)
}

async fn update(
    State(s): State<App>,
    actor: Staff,
    Path(raw): Path<String>,
    Json(payload): Json<SeriesPatch>,
) -> Result<Json<serde_json::Value>> {
    let _guard = s.staff_lock(actor, None).await?;
    let id = id(raw)?;
    let current = s.db.series_by_id(id).await?.ok_or(Failure::Missing)?;
    let value = patch(&current, payload);
    if !valid(&value) {
        return Err(Failure::Invalid);
    }
    if s.db
        .series(&value.slug, false)
        .await?
        .is_some_and(|s| s.id != id)
    {
        return Err(Failure::DuplicateSeries);
    }
    let Some(series) = s.db.update_series(id, &value).await? else {
        return Err(Failure::Missing);
    };
    s.changed();
    Ok(Json(response(&series, s.db.series_post_count(id).await?)))
}

async fn remove(
    State(s): State<App>,
    actor: Staff,
    Path(raw): Path<String>,
) -> Result<Json<serde_json::Value>> {
    let _guard = s.staff_lock(actor, None).await?;
    let id = id(raw)?;
    if !s.db.delete_series(id).await? {
        return Err(Failure::Missing);
    }
    s.changed();
    Ok(Json(json!({"success":true,"message":"系列已删除"})))
}

async fn toggle(
    State(s): State<App>,
    actor: Staff,
    Path(raw): Path<String>,
) -> Result<Json<serde_json::Value>> {
    let _guard = s.staff_lock(actor, None).await?;
    let id = id(raw)?;
    let Some(series) = s.db.toggle_series(id).await? else {
        return Err(Failure::Missing);
    };
    s.changed();
    Ok(Json(response(&series, s.db.series_post_count(id).await?)))
}

async fn complete(
    State(s): State<App>,
    Json(input): Json<CompleteInput>,
) -> Result<Json<Vec<serde_json::Value>>> {
    if !(1..=100).contains(&input.query.chars().count()) {
        return Err(Failure::Invalid);
    }
    let query = input.query.trim();
    if query.is_empty() {
        return Ok(Json(Vec::new()));
    }
    Ok(Json(
        s.db.series_suggestions(query)
            .await?
            .into_iter()
            .map(|row| json!({"id":row.id,"title":row.title,"slug":row.slug}))
            .collect(),
    ))
}

async fn page(State(s): State<App>, Extension(l): Extension<Lang>) -> Result<Html<String>> {
    Ok(Html(s.page(l).series_index(&s.db.series_list(true).await?)))
}

async fn detail_page(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Path(slug): Path<String>,
) -> Result<Response> {
    let Some(series) = s.db.series(&slug, true).await? else {
        return Ok(public::not_found(&s, l));
    };
    let posts = s.db.series_chapters(series.id, true).await?;
    Ok(Html(s.page(l).series_detail(&series, &posts)).into_response())
}

async fn manage(
    State(s): State<App>,
    _actor: Staff,
    Extension(l): Extension<Lang>,
) -> Result<Html<String>> {
    Ok(Html(s.page(l).manage_series(
        &s.db.series_list(false).await?,
        SeriesForm {
            selected: None,
            error: None,
            submitted: None,
        },
    )))
}

fn native_input(form: NativeSeriesForm) -> SeriesInput {
    SeriesInput {
        title: form.title.trim().into(),
        title_en: form.title_en.trim().into(),
        title_ja: form.title_ja.trim().into(),
        title_zh_hant: form.title_zh_hant.trim().into(),
        description: (!form.description.trim().is_empty()).then(|| form.description.trim().into()),
        description_en: (!form.description_en.trim().is_empty())
            .then(|| form.description_en.trim().into()),
        description_ja: (!form.description_ja.trim().is_empty())
            .then(|| form.description_ja.trim().into()),
        description_zh_hant: (!form.description_zh_hant.trim().is_empty())
            .then(|| form.description_zh_hant.trim().into()),
        slug: form.slug.trim().into(),
        cover_image: (!form.cover_image.trim().is_empty()).then(|| form.cover_image.trim().into()),
        is_active: form.is_active.as_deref() == Some("1"),
        sort_order: form.sort_order,
    }
}

async fn create_form(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Form(form): Form<NativeSeriesForm>,
) -> Result<Response> {
    let _guard = s.staff_lock(actor, None).await?;
    save_form(&s, l, None, native_input(form)).await
}

async fn save_form(
    s: &Service,
    l: Lang,
    current: Option<Series>,
    value: SeriesInput,
) -> Result<Response> {
    let error = if !valid(&value) {
        Some(l.text(
            "请检查系列标题、地址和排序。",
            "Check the title, slug and order.",
            "タイトル、スラッグ、順序を確認してください。",
            "請檢查系列標題、網址和排序。",
        ))
    } else if s
        .db
        .series(&value.slug, false)
        .await?
        .is_some_and(|row| Some(row.id) != current.as_ref().map(|s| s.id))
    {
        Some(Failure::DuplicateSeries.message(l))
    } else {
        None
    };
    if error.is_some() {
        return Ok((
            Status::BAD_REQUEST,
            Html(s.page(l).manage_series(
                &s.db.series_list(false).await?,
                SeriesForm {
                    selected: current.as_ref(),
                    error,
                    submitted: Some(&value),
                },
            )),
        )
            .into_response());
    }
    if let Some(row) = current {
        if s.db.update_series(row.id, &value).await?.is_none() {
            return Ok(public::not_found(s, l));
        }
    } else if s.db.create_series(&value).await?.is_none() {
        return Err(Failure::DuplicateSeries);
    }
    s.changed();
    Ok(redirect(l, "/admin/content/series"))
}

async fn edit_form(
    State(s): State<App>,
    _actor: Staff,
    Extension(l): Extension<Lang>,
    Path(raw): Path<String>,
) -> Result<Html<String>> {
    let series = s.db.series_by_id(id(raw)?).await?.ok_or(Failure::Missing)?;
    Ok(Html(s.page(l).manage_series(
        &s.db.series_list(false).await?,
        SeriesForm {
            selected: Some(&series),
            error: None,
            submitted: None,
        },
    )))
}

async fn update_form(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Path(raw): Path<String>,
    Form(form): Form<NativeSeriesForm>,
) -> Result<Response> {
    let _guard = s.staff_lock(actor, None).await?;
    let Some(current) = s.db.series_by_id(id(raw)?).await? else {
        return Ok(public::not_found(&s, l));
    };
    save_form(&s, l, Some(current), native_input(form)).await
}

async fn delete_form(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Path(raw): Path<String>,
) -> Result<Response> {
    let _guard = s.staff_lock(actor, None).await?;
    if !s.db.delete_series(id(raw)?).await? {
        return Ok(public::not_found(&s, l));
    }
    s.changed();
    Ok(redirect(l, "/admin/content/series"))
}

async fn toggle_form(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Path(raw): Path<String>,
) -> Result<Response> {
    let _guard = s.staff_lock(actor, None).await?;
    if s.db.toggle_series(id(raw)?).await?.is_none() {
        return Ok(public::not_found(&s, l));
    }
    s.changed();
    Ok(redirect(l, "/admin/content/series"))
}
