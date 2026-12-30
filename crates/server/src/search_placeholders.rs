//! Staff mutations and native forms for the small ordered site lists.
use super::*;
use announcements::{Issue, Outcome};
use axum::extract::rejection::JsonRejection;
use rosetta_database::search_placeholders::{
    LANGS, List, Placeholder, Row, Translations, localized,
};
use rosetta_web::search_placeholders::Panel;
use serde_json::{Map, Value};
use std::collections::HashMap;

pub(super) type Patch = Map<String, Value>;
type Body = std::result::Result<Json<Patch>, JsonRejection>;
type Params = Query<HashMap<String, String>>;

pub(super) fn api() -> Router<App> {
    management::<Placeholder>(
        "/api/search-placeholders",
        "/api/search-placeholders/{placeholder_id}",
        "/api/search-placeholders/all",
    )
    .route("/api/search-placeholders", get(public))
}
pub(super) fn routes(l: Lang) -> Router<App> {
    panel::<Placeholder>(l)
}

pub(super) trait Managed: Panel + Send + Sync + 'static {
    const MISSING: &'static str;
    const DELETED: &'static str;
    fn prepare(_patch: &mut Patch) -> Outcome<()> {
        Ok(())
    }
    fn validate(row: &mut Row<Self>, list: &[Row<Self>]) -> Outcome<()>;
    fn removed(_id: i64, _list: &mut Vec<Row<Self>>) {}
    fn matches(&self, _q: &HashMap<String, String>) -> bool {
        true
    }
}

pub(super) fn clean(values: &mut Translations, field: &str, max: usize) -> Outcome<()> {
    values.retain(|_, s| !s.trim().is_empty());
    for (key, s) in values.iter_mut() {
        if !LANGS.contains(&key.as_str()) || s.chars().count() > max || s.contains('\0') {
            return Err(Issue::field(field));
        }
        *s = s.trim().to_string();
    }
    if values.is_empty() {
        return Err(Issue::field(field));
    }
    Ok(())
}

impl Managed for Placeholder {
    const MISSING: &'static str = "搜索占位符不存在";
    const DELETED: &'static str = "搜索占位符已删除";
    fn validate(row: &mut Row<Self>, _: &[Row<Self>]) -> Outcome<()> {
        clean(&mut row.data.text, "text", 500)
    }
}

async fn public(
    State(s): State<App>,
    headers: HeaderMap,
    Query(q): Params,
) -> Outcome<Json<Vec<String>>> {
    let lang = match q.get("lang").map(String::as_str) {
        None | Some("") => LANGS[users::language(&headers) as usize],
        Some("en" | "en-US" | "en-GB") => "en",
        Some("ja" | "ja-JP") => "ja",
        Some("zh_Hant" | "zh-Hant" | "zh-TW" | "zh-HK") => "zh_Hant",
        _ => "zh",
    };
    let rows = s.db.site_list::<Placeholder>().await?;
    Ok(Json(
        rows.iter()
            .filter(|r| r.is_active)
            .map(|r| localized(&r.data.text, lang))
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .collect(),
    ))
}

pub(super) fn management<T: Managed>(base: &str, item: &str, staff: &str) -> Router<App> {
    Router::new()
        .route(base, post(create::<T>))
        .route(item, put(update::<T>).delete(remove::<T>))
        .route(staff, get(list::<T>))
}

async fn list<T: Managed>(
    State(s): State<App>,
    staff: Result<Staff>,
    Query(q): Params,
) -> Outcome<Json<Vec<Row<T>>>> {
    staff?;
    let mut rows = s.db.site_list::<T>().await?;
    rows.retain(|r| r.data.matches(&q));
    Ok(Json(rows))
}

fn id(raw: &str) -> Outcome<i64> {
    raw.parse()
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(|| Issue::Field("path.id".into()))
}

fn payload(input: Body) -> Outcome<Patch> {
    input
        .map(|Json(v)| v)
        .map_err(|_| Issue::Field("body".into()))
}

fn apply<T: Managed>(list: &mut List<T>, key: Option<i64>, mut patch: Patch) -> Outcome<Row<T>> {
    let index = key
        .map(|k| {
            list.items
                .iter()
                .position(|r| r.id == k)
                .ok_or(Issue::Missing(T::MISSING))
        })
        .transpose()?;
    let mut row = match index {
        Some(i) => list.items[i].clone(),
        None => Row {
            created_at: announcements::now()?,
            ..Default::default()
        },
    };
    T::prepare(&mut patch)?;
    if let Some(v) = patch.remove("order") {
        row.order = v
            .as_u64()
            .and_then(|n| n.try_into().ok())
            .ok_or_else(|| Issue::field("order"))?;
    }
    if let Some(v) = patch.remove("is_active") {
        row.is_active = v.as_bool().ok_or_else(|| Issue::field("is_active"))?;
    }
    let mut data = serde_json::to_value(&row.data).map_err(|_| Failure::Internal)?;
    for (k, v) in patch {
        let field = data.get_mut(&k).ok_or_else(|| Issue::field(&k))?;
        *field = v;
    }
    row.data = serde_json::from_value(data).map_err(|_| Issue::Field("body".into()))?;
    T::validate(&mut row, &list.items)?;
    if let Some(i) = index {
        list.items[i] = row.clone();
        Ok(row)
    } else {
        Ok(list.insert(row)?)
    }
}

async fn save<T: Managed>(
    s: &Service,
    staff: Staff,
    h: &HeaderMap,
    key: Option<i64>,
    patch: Patch,
) -> Outcome<Row<T>> {
    let _guard = s.active_staff_lock(staff, h).await?;
    s.db.edit_site_list(|list| apply(list, key, patch)).await
}

async fn delete<T: Managed>(
    s: &Service,
    staff: Staff,
    h: &HeaderMap,
    key: i64,
) -> Outcome<Json<Value>> {
    let _guard = s.active_staff_lock(staff, h).await?;
    s.db.edit_site_list(|list: &mut List<T>| {
        let index = list
            .items
            .iter()
            .position(|r| r.id == key)
            .ok_or(Issue::Missing(T::MISSING))?;
        list.items.remove(index);
        T::removed(key, &mut list.items);
        Ok(Json(json!({"success":true,"message":T::DELETED})))
    })
    .await
}

async fn create<T: Managed>(
    State(s): State<App>,
    staff: Result<Staff>,
    h: HeaderMap,
    input: Body,
) -> Outcome<(Status, Json<Row<T>>)> {
    Ok((
        Status::CREATED,
        Json(save(&s, staff?, &h, None, payload(input)?).await?),
    ))
}
async fn update<T: Managed>(
    State(s): State<App>,
    staff: Result<Staff>,
    h: HeaderMap,
    Path(k): Path<String>,
    input: Body,
) -> Outcome<Json<Row<T>>> {
    Ok(Json(
        save(&s, staff?, &h, Some(id(&k)?), payload(input)?).await?,
    ))
}
async fn remove<T: Managed>(
    State(s): State<App>,
    staff: Result<Staff>,
    h: HeaderMap,
    Path(k): Path<String>,
) -> Outcome<Json<Value>> {
    delete::<T>(&s, staff?, &h, id(&k)?).await
}

pub(super) fn panel<T: Managed>(l: Lang) -> Router<App> {
    Router::new().route(&l.path(T::PATH), get(index::<T>).post(submit::<T>))
}

async fn index<T: Managed>(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    _: Staff,
) -> Result<Html<String>> {
    Ok(Html(
        s.page(l).site_list(&s.db.site_list::<T>().await?, false),
    ))
}

async fn form<T: Managed>(
    s: &Service,
    staff: Staff,
    h: &HeaderMap,
    mut data: HashMap<String, String>,
) -> Outcome<()> {
    let key = data.remove("id").as_deref().map(id).transpose()?;
    match (data.remove("action").as_deref(), key) {
        (Some("delete"), Some(key)) => return delete::<T>(s, staff, h, key).await.map(|_| ()),
        (Some("save"), _) => {}
        _ => return Err(Issue::field("action")),
    }
    let mut patch = Patch::new();
    for (field, shown) in [("is_active", T::ACTIVE), ("target_blank", T::BLANK)] {
        if shown {
            patch.insert(field.into(), Value::Bool(data.remove(field).is_some()));
        }
    }
    for (k, v) in data {
        if let Some((name, lang)) = k.split_once('.') {
            let object = patch.entry(name).or_insert_with(|| json!({}));
            object
                .as_object_mut()
                .ok_or_else(|| Issue::field(name))?
                .insert(lang.into(), Value::String(v));
            continue;
        }
        let value = match k.as_str() {
            "icon" | "logo" | "parent_id" if v.is_empty() => Value::Null,
            "parent_id" | "order" => Value::from(v.parse::<i64>().map_err(|_| Issue::field(&k))?),
            _ => Value::String(v),
        };
        patch.insert(k, value);
    }
    save::<T>(s, staff, h, key, patch).await?;
    Ok(())
}

async fn submit<T: Managed>(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    staff: Staff,
    h: HeaderMap,
    Form(data): Form<HashMap<String, String>>,
) -> Outcome<Response> {
    match form::<T>(&s, staff, &h, data).await {
        Ok(()) => Ok(redirect(l, T::PATH)),
        Err(Issue::Field(_) | Issue::Invalid(_)) => Ok((
            Status::UNPROCESSABLE_ENTITY,
            Html(s.page(l).site_list(&s.db.site_list::<T>().await?, true)),
        )
            .into_response()),
        Err(e) => Err(e),
    }
}
