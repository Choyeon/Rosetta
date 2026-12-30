//! Enhance the native UTC form without relying on the browser's current
//! offset. The offset at the selected date may differ across DST boundaries.

use js_sys::Date;
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Document, Element, HtmlInputElement};

fn wall_time(date: &Date) -> String {
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        date.get_full_year(),
        date.get_month() + 1,
        date.get_date(),
        date.get_hours(),
        date.get_minutes(),
        date.get_seconds()
    )
}

fn sync(field: &HtmlInputElement, hidden: &HtmlInputElement, preview: &Element) {
    let mut text = field.value();
    if text.len() == 16 {
        text.push_str(":00");
    }
    let date = Date::new(&JsValue::from_str(&text));
    // A nonexistent local time (spring forward) is silently normalized by
    // Date. Never submit the normalized value in place of the requested one.
    if text.is_empty() || date.get_time().is_nan() || wall_time(&date) != text {
        hidden.set_value("");
        preview.set_text_content(None);
        let invalid = field.get_attribute("data-invalid").unwrap_or_default();
        field.set_custom_validity(if text.is_empty() { "" } else { &invalid });
        return;
    }
    field.set_custom_validity("");
    // On a fall-back day two instants share one wall time. Re-submitting
    // the unchanged form must preserve the approved occurrence and precision.
    let iso = field
        .get_attribute("data-utc")
        .filter(|original| wall_time(&Date::new(&JsValue::from_str(original))) == text)
        .unwrap_or_else(|| String::from(date.to_iso_string()));
    hidden.set_value(&iso);
    let utc = iso
        .trim_end_matches('Z')
        .trim_end_matches('0')
        .trim_end_matches('.');
    preview.set_text_content(Some(&format!("{} UTC", utc.replace('T', " "))));
}

pub(super) fn enhance(doc: &Document) -> Result<(), JsValue> {
    let forms = doc.query_selector_all(".set-schedule form")?;
    for i in 0..forms.length() {
        let form = forms.item(i).ok_or(JsValue::NULL)?.dyn_into::<Element>()?;
        let field = form
            .query_selector("input[type=datetime-local]")?
            .ok_or(JsValue::NULL)?
            .dyn_into::<HtmlInputElement>()?;
        if field.type_() != "datetime-local" || field.matches(":focus")? {
            continue;
        }
        let label = form.query_selector("[data-local]")?.ok_or(JsValue::NULL)?;
        let preview = form.query_selector("output")?.ok_or(JsValue::NULL)?;
        let initial = field.value();
        let hidden = doc
            .create_element("input")?
            .dyn_into::<HtmlInputElement>()?;
        hidden.set_type("hidden");
        let (f, h, p) = (field.clone(), hidden.clone(), preview.clone());
        let update = Closure::<dyn FnMut()>::new(move || sync(&f, &h, &p));
        for event in ["input", "change"] {
            field.add_event_listener_with_callback(event, update.as_ref().unchecked_ref())?;
        }
        update.forget();
        form.append_child(&hidden)?;
        field.set_name("");
        hidden.set_name("scheduled_at");
        label.set_text_content(label.get_attribute("data-local").as_deref());
        if !initial.is_empty() {
            let date = Date::new(&JsValue::from_str(&format!("{initial}Z")));
            field.set_value(&wall_time(&date));
        }
        sync(&field, &hidden, &preview);
    }
    Ok(())
}
