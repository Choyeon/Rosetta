//! Keep per-field overrides separate from both the legacy object and flat keys.
use super::*;

const ABOUT: &str = "about_page_html";

pub(super) fn overrides(rows: &[(String, String)]) -> Fields {
    let mut result = group_row(rows, "basic", BASIC);
    for (key, value) in rows {
        if let Some(name) = key.strip_prefix("basic.")
            && let Some(&(_, field)) = BASIC.iter().find(|(k, _)| *k == name)
            && fields::valid(field, value)
        {
            result.insert(name.to_owned(), value.clone());
        }
    }
    // Match Database::about_content exactly, including an explicit empty
    // override. Keep legacy markup editable as escaped text, never as HTML.
    let body = rows
        .iter()
        .find(|(k, _)| k == "basic.about_page_html")
        .map(|(_, v)| v.clone())
        .or_else(|| {
            let (_, raw) = rows.iter().find(|(k, _)| k == "basic")?;
            serde_json::from_str::<Value>(raw).ok()?[ABOUT]
                .as_str()
                .map(str::to_owned)
        });
    result.insert(ABOUT.into(), body.unwrap_or_default());
    result
}

impl Stored {
    // Do not synthesize overrides in storage. Unset keys follow the flat form.
    pub(crate) fn public_basic(&self, s: &Service) -> Fields {
        BASIC
            .iter()
            .map(|&(key, field)| {
                let value = self
                    .basic
                    .get(key)
                    .or_else(|| self.flat.get(field))
                    .map(String::as_str)
                    .unwrap_or_else(|| match key {
                        "site_name" => installed_name(s),
                        "description" => DESCRIPTION,
                        "keywords" => KEYWORDS,
                        _ => "",
                    });
                (key.to_owned(), value.to_owned())
            })
            .collect()
    }

    pub(crate) fn basic_view(&self, s: &Service) -> Fields {
        let mut view = self.public_basic(s);
        view.insert(
            ABOUT.into(),
            self.basic.get(ABOUT).cloned().unwrap_or_default(),
        );
        view
    }
}

pub(crate) async fn patch_basic(
    s: App,
    actor: Staff,
    headers: HeaderMap,
    payload: Value,
) -> Result<Response> {
    let Value::Object(input) = payload else {
        return Ok((Status::BAD_REQUEST, Failure::Invalid).into_response());
    };
    let mut edits = Fields::new();
    if let Some(value) = input.get(ABOUT) {
        let text = value
            .as_str()
            .ok_or(Failure::Invalid)?
            .replace("\r\n", "\n");
        if text.chars().count() > rosetta_web::pages::ABOUT_LIMIT
            || text.contains(['<', '>'])
            || text
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
        {
            return Err(Failure::Invalid);
        }
        edits.insert(ABOUT.into(), text.trim().to_owned());
    }
    for &(key, field) in BASIC {
        if let Some(value) = input.get(key) {
            let text = value
                .as_str()
                .filter(|v| fields::valid(field, v))
                .ok_or(Failure::Invalid)?;
            edits.insert(key.to_owned(), text.to_owned());
        }
    }
    let _guard = s.active_staff_lock(actor, &headers).await?;
    let before = s.seo_config.read(&s.db).await?.site.basic_view(&s);
    edits.retain(|key, value| before.get(key) != Some(value));
    let changed: Vec<_> = edits.keys().cloned().collect();
    let fields = edits
        .into_iter()
        .map(|(k, v)| (format!("basic.{k}"), v))
        .collect();
    let config = s.save_config(&fields).await?;
    Ok(Json(json!({
        "success":true, "group":"basic", "data":config.site.basic_view(&s), "changed":changed
    }))
    .into_response())
}
