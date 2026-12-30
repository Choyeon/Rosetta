//! All controls work without WASM except the optional page-wide checkbox.
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Document, Event, HtmlInputElement};

pub(super) fn enhance(doc: &Document) -> Result<(), JsValue> {
    let Some(form) = doc.query_selector("#batch, #batch-confirm")? else {
        return Ok(());
    };
    if let Some(master) = doc.get_element_by_id("batch-all") {
        let master = master.dyn_into::<HtmlInputElement>()?;
        let count = doc.get_element_by_id("batch-count").ok_or(JsValue::NULL)?;
        let inputs = form.query_selector_all("input[name=item]")?;
        let boxes: Vec<HtmlInputElement> = (0..inputs.length())
            .filter_map(|i| inputs.item(i)?.dyn_into().ok())
            .collect();
        let change = Closure::<dyn Fn(Event)>::new(move |event: Event| {
            if event
                .target()
                .is_some_and(|t| t.dyn_ref::<HtmlInputElement>() == Some(&master))
            {
                for item in &boxes {
                    item.set_checked(master.checked());
                }
            }
            let n = boxes.iter().filter(|item| item.checked()).count();
            count.set_text_content(Some(&n.to_string()));
            master.set_indeterminate(n > 0 && n < boxes.len());
            master.set_checked(n == boxes.len());
        });
        form.add_event_listener_with_callback("change", change.as_ref().unchecked_ref())?;
        change.forget();
        form.query_selector(".bulk-select")?
            .ok_or(JsValue::NULL)?
            .remove_attribute("hidden")?;
        form.dispatch_event(&Event::new("change")?)?;
    }
    // Keep the submitter's name and value in the native POST. Disabled
    // submitters would be omitted from the form data.
    let target = form.clone();
    let submit = Closure::<dyn Fn(Event)>::new(move |e: Event| {
        if target.has_attribute("aria-busy") {
            e.prevent_default();
        } else {
            let _ = target.set_attribute("aria-busy", "true");
        }
    });
    form.add_event_listener_with_callback("submit", submit.as_ref().unchecked_ref())?;
    submit.forget();
    let reset = Closure::<dyn Fn(Event)>::new(move |_| {
        let _ = form.remove_attribute("aria-busy");
        if form.id() == "batch" {
            if let Ok(items) = form.query_selector_all("input[name=item]") {
                for i in 0..items.length() {
                    if let Some(input) = items
                        .item(i)
                        .and_then(|v| v.dyn_into::<HtmlInputElement>().ok())
                    {
                        input.set_checked(false);
                    }
                }
            }
            if let Ok(event) = Event::new("change") {
                let _ = form.dispatch_event(&event);
            }
        }
    });
    if let Some(window) = web_sys::window() {
        window.add_event_listener_with_callback("pageshow", reset.as_ref().unchecked_ref())?;
        reset.forget();
    }
    Ok(())
}
