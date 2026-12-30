use super::*;
use announcements::{Issue, Outcome};
use rosetta_database::{navigation::Navigation, search_placeholders::Row};
use search_placeholders::{Managed, Patch, clean};
use std::collections::{HashMap, HashSet};

pub(super) fn routes(l: Lang) -> Router<App> {
    search_placeholders::panel::<Navigation>(l)
}
pub(super) fn api() -> Router<App> {
    search_placeholders::management::<Navigation>(
        "/api/navigations",
        "/api/navigations/{nav_id}",
        "/api/admin/navigations",
    )
    .route("/api/navigations", get(public))
}

/// Only data validation. Do not resolve hosts or request remote resources.
pub(super) fn safe_url(raw: &str, max: usize, local: bool) -> bool {
    if raw.is_empty()
        || raw.chars().count() > max
        || raw.contains(['\\', '<', '>', '"'])
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return false;
    }
    if local && (raw.starts_with('#') || (raw.starts_with('/') && !raw.starts_with("//"))) {
        return true;
    }
    raw.split_once("://")
        .is_some_and(|(_, tail)| !tail.starts_with('/'))
        && Url::parse(raw).is_ok_and(|u| {
            matches!(u.scheme(), "https" | "http")
                && u.has_host()
                && u.username().is_empty()
                && u.password().is_none()
        })
}

impl Managed for Navigation {
    const MISSING: &'static str = "导航不存在";
    const DELETED: &'static str = "导航已删除";
    fn prepare(patch: &mut Patch) -> Outcome<()> {
        if patch.contains_key("updated_at") {
            return Err(Issue::field("updated_at"));
        }
        Ok(())
    }
    fn validate(row: &mut Row<Self>, list: &[Row<Self>]) -> Outcome<()> {
        let data = &mut row.data;
        clean(&mut data.title, "title", 200)?;
        if !safe_url(&data.url, 200, true) {
            return Err(Issue::field("url"));
        }
        if data
            .icon
            .as_ref()
            .is_some_and(|v| v.chars().count() > 100 || v.chars().any(char::is_control))
        {
            return Err(Issue::field("icon"));
        }
        if !matches!(data.location.as_str(), "header" | "footer" | "sidebar") {
            return Err(Issue::field("location"));
        }
        let mut parent = data.parent_id;
        let mut seen = HashSet::from([row.id]);
        while let Some(id) = parent {
            if !seen.insert(id) {
                return Err(Issue::field("parent_id"));
            }
            let ancestor = list
                .iter()
                .find(|r| r.id == id)
                .ok_or_else(|| Issue::field("parent_id"))?;
            parent = ancestor.data.parent_id;
        }
        Ok(())
    }
    fn matches(&self, q: &HashMap<String, String>) -> bool {
        q.get("location")
            .is_none_or(|v| v.is_empty() || v == &self.location)
    }
    fn removed(id: i64, list: &mut Vec<Row<Self>>) {
        let mut removed = HashSet::from([id]);
        loop {
            let before = list.len();
            list.retain(|row| {
                if row.data.parent_id.is_some_and(|p| removed.contains(&p)) {
                    removed.insert(row.id);
                    return false;
                }
                true
            });
            if before == list.len() {
                break;
            }
        }
    }
}
async fn public(
    State(s): State<App>,
    Query(q): Query<HashMap<String, String>>,
) -> Outcome<Json<Vec<Row<Navigation>>>> {
    let mut rows = s.db.site_list::<Navigation>().await?;
    rows.retain(|r| r.is_active && r.data.matches(&q));
    Ok(Json(rows))
}
