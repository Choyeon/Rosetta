//! DOM listeners have the lifetime of this editor document.

use std::{cell::Cell, rc::Rc};

use js_sys::{Array, JSON, JsString};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    Document, EventTarget, Headers, HtmlDocument, HtmlElement, HtmlInputElement, HtmlSelectElement,
    HtmlTextAreaElement, KeyboardEvent, RequestInit, Response, Storage, Window,
};

type Result<T> = std::result::Result<T, JsValue>;

fn element<T: JsCast>(doc: &Document, id: &str) -> Result<T> {
    doc.get_element_by_id(id)
        .ok_or_else(|| JsValue::from_str(id))?
        .dyn_into()
        .map_err(Into::into)
}

fn listen(target: &EventTarget, event: &str, handler: impl FnMut() + 'static) -> Result<()> {
    let callback = Closure::<dyn FnMut()>::new(handler);
    target.add_event_listener_with_callback(event, callback.as_ref().unchecked_ref())?;
    callback.forget();
    Ok(())
}

struct Messages {
    saved: &'static str,
    unavailable: &'static str,
    preview_error: &'static str,
    save_first: &'static str,
}

fn messages(doc: &Document) -> Messages {
    let lang = doc
        .document_element()
        .and_then(|root| root.get_attribute("lang"))
        .unwrap_or_default();
    let (saved, unavailable, preview_error, save_first) = match lang.as_str() {
        "en" => (
            "Draft saved locally",
            "Local draft unavailable",
            "Preview unavailable. Try again.",
            "Save your edits as a draft first, or reload to use the server copy.",
        ),
        "ja" => (
            "下書きを端末に保存しました",
            "端末に保存できません",
            "プレビューできません。再試行してください。",
            "変更を下書きに保存するか、再読み込みしてサーバーの内容を使用してください。",
        ),
        "zh-Hant" | "zh_Hant" | "zh-TW" => (
            "草稿已儲存在本機",
            "無法儲存本機草稿",
            "預覽失敗，請重試",
            "請先將修改儲存為草稿，或重新整理以使用伺服器上的版本。",
        ),
        _ => (
            "草稿已保存到本机",
            "无法保存本机草稿",
            "预览失败，请重试",
            "请先将修改保存为草稿，或刷新页面使用服务器上的版本。",
        ),
    };
    Messages {
        saved,
        unavailable,
        preview_error,
        save_first,
    }
}

const PENDING: &str = "rosetta:pending";

// The server echoes the per-submission receipt only after the transaction commits.
// A different tab may have written a newer draft while the request was in flight.
fn finish_submission(window: &Window) -> Result<()> {
    let location = window.location();
    let query = location.search()?;
    let Some(receipt) = query.strip_prefix("?saved=") else {
        return Ok(());
    };
    let Some(store) = window.session_storage()? else {
        return Ok(());
    };
    let Some(raw) = store.get_item(PENDING)? else {
        return Ok(());
    };
    let record = JSON::parse(&raw)?.dyn_into::<Array>()?;
    if record.get(0).as_string().as_deref() != Some(receipt) {
        return Ok(());
    }
    store.remove_item(PENDING)?;
    let key = record.get(1).as_string().ok_or(JsValue::NULL)?;
    let snapshot = record.get(2).as_string().ok_or(JsValue::NULL)?;
    if key.starts_with("rosetta:draft:")
        && let Some(local) = window.local_storage()?
        && local.get_item(&key)?.as_deref() == Some(&snapshot)
    {
        local.remove_item(&key)?;
    }
    window
        .history()?
        .replace_state_with_url(&JsValue::NULL, "", Some(&location.pathname()?))
}

struct SavedDraft {
    title: String,
    slug: String,
    body: String,
    // Three-field drafts predate taxonomy. Missing fields must leave selections intact.
    category: Option<String>,
    tags: Option<Vec<String>>,
}

struct Editor {
    window: Window,
    form: HtmlElement,
    title: HtmlInputElement,
    slug: HtmlInputElement,
    body: HtmlTextAreaElement,
    category: HtmlSelectElement,
    default_category: String,
    tags: Vec<HtmlInputElement>,
    count: HtmlElement,
    status: HtmlElement,
    preview: HtmlElement,
    rendered: HtmlElement,
    tools: [HtmlElement; 3],
    storage: Option<Storage>,
    rejected: bool,
    key: String,
    messages: Messages,
    generation: Cell<u32>,
    timer: Cell<Option<i32>>,
}

impl Editor {
    fn count_words(&self, body: &str) {
        self.count
            .set_text_content(Some(&rosetta_shared::word_count(body).to_string()));
    }

    fn save(&self) {
        let body = self.body.value();
        self.count_words(&body);
        let message = match self.save_fields(&body) {
            Ok(true) => self.messages.saved,
            Ok(false) => "",
            Err(_) => self.messages.unavailable,
        };
        self.status.set_text_content(Some(message));
    }

    // The receipt must use exactly the same representation as the local draft.
    fn snapshot(&self, title: &str, slug: &str, body: &str) -> Result<JsString> {
        let tags: Array = self
            .tags
            .iter()
            .filter(|t| t.checked())
            .map(|t| JsValue::from(t.value()))
            .collect();
        JSON::stringify(&Array::of5(
            &title.into(),
            &slug.into(),
            &body.into(),
            &self.category.value().into(),
            &tags,
        ))
    }

    fn unchanged(&self, title: &str, slug: &str, body: &str) -> Result<bool> {
        // Failed POSTs echo the rejected edit as the control default. Undoing
        // a keystroke back to it must not erase the only persistent copy.
        Ok(!self.rejected
            && title == self.title.default_value()
            && slug == self.slug.default_value()
            && body == self.body.default_value()?
            && self.category.value() == self.default_category
            && self.tags.iter().all(|t| t.checked() == t.default_checked()))
    }

    fn save_fields(&self, body: &str) -> Result<bool> {
        let storage = self.storage.as_ref().ok_or(JsValue::NULL)?;
        let title = self.title.value();
        let slug = self.slug.value();
        if self.unchanged(&title, &slug, body)? {
            storage.remove_item(&self.key)?;
            return Ok(false);
        }
        let data = self.snapshot(&title, &slug, body)?;
        storage.set_item(&self.key, &String::from(data))?;
        Ok(true)
    }

    // These independent forms act on the saved snapshot. Leaving the editor
    // can change its local storage key, stranding unsaved edits.
    fn protect_edits(self: &Rc<Self>, doc: &Document) -> Result<()> {
        let forms = doc.query_selector_all(
            "details.withdraw form, details.move-to-trash form, details.discard-draft form, .schedule-panel form",
        )?;
        for i in 0..forms.length() {
            let Some(form) = forms.item(i) else { continue };
            let recovery = element::<HtmlElement>(doc, "recovery")?;
            let editor = self.clone();
            let check = Closure::<dyn FnMut(web_sys::Event)>::new(move |event: web_sys::Event| {
                if editor.form.has_attribute("inert") {
                    event.prevent_default();
                    if !recovery.hidden() {
                        recovery.scroll_into_view();
                    }
                } else if !editor
                    .unchanged(
                        &editor.title.value(),
                        &editor.slug.value(),
                        &editor.body.value(),
                    )
                    .unwrap_or(false)
                {
                    event.prevent_default();
                    if editor.timer.get().is_some() {
                        editor.cancel_save();
                        editor.save();
                    }
                    editor
                        .status
                        .set_text_content(Some(editor.messages.save_first));
                    editor.status.scroll_into_view();
                }
            });
            form.add_event_listener_with_callback("submit", check.as_ref().unchecked_ref())?;
            check.forget();
        }
        Ok(())
    }

    fn saved_fields(&self, raw: &str) -> Option<SavedDraft> {
        let fields = JSON::parse(raw).ok()?.dyn_into::<Array>().ok()?;
        // Setting a missing select value would silently deselect the current category.
        let category = fields.get(3).as_string().filter(|slug| {
            (0..self.category.length()).any(|i| {
                self.category
                    .item(i)
                    .and_then(|o| o.get_attribute("value"))
                    .as_ref()
                    == Some(slug)
            })
        });
        let tags = fields
            .get(4)
            .dyn_into::<Array>()
            .ok()
            .and_then(|values| values.iter().map(|value| value.as_string()).collect());
        Some(SavedDraft {
            title: fields.get(0).as_string()?,
            slug: fields.get(1).as_string()?,
            body: fields.get(2).as_string()?,
            category,
            tags,
        })
    }

    fn cancel_save(&self) {
        if let Some(id) = self.timer.take() {
            self.window.clear_timeout_with_handle(id);
        }
    }

    fn track_submission(&self, field: &HtmlInputElement) -> Result<()> {
        let Some(store) = self.window.session_storage()? else {
            return Ok(());
        };
        let snapshot =
            self.snapshot(&self.title.value(), &self.slug.value(), &self.body.value())?;
        let mut nonce = [0u8; 16];
        self.window
            .crypto()?
            .get_random_values_with_u8_array(&mut nonce)?;
        let id = format!("{:032x}", u128::from_le_bytes(nonce));
        let record = Array::of3(
            &JsValue::from_str(&id),
            &JsValue::from_str(&self.key),
            &snapshot,
        );
        store.set_item(PENDING, &String::from(JSON::stringify(&record)?))?;
        field.set_value(&id);
        Ok(())
    }

    fn watch_input(self: &Rc<Self>) -> Result<()> {
        let editor = self.clone();
        let save = Closure::<dyn FnMut()>::new(move || {
            editor.timer.set(None);
            editor.save();
        });
        let editor = self.clone();
        listen(&self.form, "input", move || {
            editor.cancel_save();
            match editor
                .window
                .set_timeout_with_callback_and_timeout_and_arguments_0(
                    save.as_ref().unchecked_ref(),
                    250,
                ) {
                Ok(id) => editor.timer.set(Some(id)),
                Err(_) => editor.save(),
            }
        })?;
        // Flush only pending keystrokes. Visiting the page and immediately
        // leaving must never erase an unaccepted recovery offer.
        for (target, event) in [
            (self.window.as_ref(), "pagehide"),
            (self.form.as_ref(), "submit"),
        ] {
            let editor = self.clone();
            listen(target, event, move || {
                if editor.timer.get().is_some() {
                    editor.cancel_save();
                    editor.save();
                }
            })?;
        }
        Ok(())
    }

    fn offer_recovery(self: &Rc<Self>, doc: &Document) -> Result<()> {
        let Some(raw) = self
            .storage
            .as_ref()
            .and_then(|s| s.get_item(&self.key).ok().flatten())
        else {
            return Ok(());
        };
        let Some(draft) = self.saved_fields(&raw) else {
            return Ok(());
        };
        if draft.title == self.title.value()
            && draft.slug == self.slug.value()
            && draft.body == self.body.value()
            && draft
                .category
                .as_ref()
                .is_none_or(|slug| *slug == self.category.value())
            && draft.tags.as_ref().is_none_or(|tags| {
                self.tags
                    .iter()
                    .all(|t| t.checked() == tags.contains(&t.value()))
            })
        {
            return Ok(());
        }
        let notice = element::<HtmlElement>(doc, "recovery")?;
        let restore = element::<HtmlElement>(doc, "restore")?;
        let discard = element::<HtmlElement>(doc, "discard-local")?;
        notice.set_hidden(false);
        // Keep typing and Ctrl+S from replacing an unreviewed local copy.
        // A rejected POST already contains the user's edits and stays selectable.
        if !self.rejected {
            self.form.set_attribute("inert", "")?;
        }
        let panel = notice.clone();
        let offered = raw.clone();
        let editor = self.clone();
        listen(&discard, "click", move || {
            if let Some(storage) = &editor.storage
                && storage.get_item(&editor.key).ok().flatten().as_deref() == Some(&raw)
            {
                let _ = storage.remove_item(&editor.key);
            }
            panel.set_hidden(true);
            let _ = editor.form.remove_attribute("inert");
            let _ = editor.body.focus();
        })?;
        let editor = self.clone();
        listen(&restore, "click", move || {
            editor.cancel_save();
            editor.set_preview(false);
            editor.title.set_value(&draft.title);
            if !editor.slug.read_only() {
                editor.slug.set_value(&draft.slug);
            }
            editor.body.set_value(&draft.body);
            if let Some(category) = &draft.category {
                editor.category.set_value(category);
            }
            if let Some(tags) = &draft.tags {
                for tag in &editor.tags {
                    tag.set_checked(tags.contains(&tag.value()));
                }
            }
            notice.set_hidden(true);
            let _ = editor.form.remove_attribute("inert");
            // Upgrade legacy three-field drafts for the submission receipt
            // only while this is still the snapshot offered to this tab.
            if editor
                .storage
                .as_ref()
                .and_then(|s| s.get_item(&editor.key).ok().flatten())
                .as_deref()
                == Some(&offered)
            {
                editor.save();
            } else {
                editor.count_words(&draft.body);
            }
            let _ = editor.body.focus();
        })
    }

    fn wrap(&self, before: &str, after: &str) -> Result<()> {
        let body = &self.body;
        if body.hidden() || body.read_only() {
            return Ok(());
        }
        body.focus()?;
        let start = body.selection_start()?.unwrap_or_default();
        let end = body.selection_end()?.unwrap_or(start);
        // DOM selection offsets refer to UTF-16 code units, including surrogate pairs.
        let selected = String::from(JsString::from(body.value()).slice(start, end));
        let replacement = format!("{before}{selected}{after}");
        // insertText preserves native undo history where supported.
        let inserted = body
            .owner_document()
            .and_then(|d| d.dyn_into::<HtmlDocument>().ok())
            .is_some_and(|doc| {
                doc.exec_command_with_show_ui_and_value("insertText", false, &replacement)
                    .unwrap_or(false)
            });
        if !inserted {
            body.set_range_text_with_start_and_end(&replacement, start, end)?;
        }
        let shift = before.len() as u32; // ASCII Markdown delimiters.
        body.set_selection_range(start + shift, end + shift)?;
        self.cancel_save();
        self.save();
        Ok(())
    }

    fn set_preview(&self, active: bool) {
        self.generation.set(self.generation.get().wrapping_add(1));
        let attribute = if active { "data-edit" } else { "data-preview" };
        if let Some(label) = self.form.get_attribute(attribute) {
            self.preview.set_text_content(Some(&label));
        }
        self.body.set_hidden(active);
        self.rendered.set_hidden(!active);
        self.rendered.set_text_content(active.then_some("…"));
        let _ = self
            .preview
            .set_attribute("aria-pressed", if active { "true" } else { "false" });
        for tool in &self.tools {
            tool.set_hidden(active);
        }
    }

    fn toggle_preview(self: &Rc<Self>) {
        let active = self.rendered.hidden();
        if active && self.body.value().trim().is_empty() {
            let _ = self.body.focus();
            return;
        }
        self.set_preview(active);
        if !active {
            let _ = self.body.focus();
            return;
        }
        if self.timer.get().is_some() {
            self.cancel_save();
            self.save();
        }
        let generation = self.generation.get();
        let editor = self.clone();
        spawn_local(async move {
            let result = editor.preview_html().await;
            if editor.generation.get() != generation {
                return;
            }
            match result {
                Ok(html) => editor.rendered.set_inner_html(&html),
                Err(_) => {
                    editor.set_preview(false);
                    editor
                        .status
                        .set_text_content(Some(editor.messages.preview_error));
                    let _ = editor.body.focus();
                }
            }
        });
    }

    async fn preview_html(&self) -> Result<String> {
        let init = RequestInit::new();
        init.set_method("POST");
        init.set_body(&self.body.value().into());
        let headers = Headers::new()?;
        headers.set("Content-Type", "text/plain;charset=UTF-8")?;
        init.set_headers(&headers);
        let request = self
            .window
            .fetch_with_str_and_init("/api/v1/preview", &init);
        let response = JsFuture::from(request).await?.dyn_into::<Response>()?;
        // Never inject login pages, error documents or JSON after a redirect.
        if !response.ok()
            || response.redirected()
            || !response
                .headers()
                .get("Content-Type")?
                .is_some_and(|mime| mime.starts_with("text/html"))
        {
            return Err(JsValue::NULL);
        }
        JsFuture::from(response.text()?)
            .await?
            .as_string()
            .ok_or(JsValue::NULL)
    }
}

#[wasm_bindgen(start)]
pub fn start() -> Result<()> {
    let Some(window) = web_sys::window() else {
        return Ok(());
    };
    let Some(doc) = window.document() else {
        return Ok(());
    };
    // Saving a server draft returns to the editor, publishing to the dashboard.
    let _ = finish_submission(&window);
    let _ = crate::schedule::enhance(&doc);
    let _ = crate::batch::enhance(&doc);
    let Ok(form) = element::<HtmlElement>(&doc, "editor") else {
        return Ok(());
    };
    let key = form
        .get_attribute("data-draft")
        .filter(|k| !k.is_empty())
        .ok_or(JsValue::NULL)?;
    let storage = window.local_storage().ok().flatten();
    let category = element::<HtmlSelectElement>(&doc, "category")?;
    let default_category = category
        .query_selector("option[selected]")?
        .and_then(|o| o.get_attribute("value"))
        .unwrap_or_default();
    let inputs = form.query_selector_all("input[type=checkbox][name=tags]")?;
    let tags = (0..inputs.length())
        .filter_map(|i| inputs.item(i)?.dyn_into().ok())
        .collect();
    let editor = Rc::new(Editor {
        window,
        rejected: form.has_attribute("data-rejected"),
        form,
        key,
        storage,
        messages: messages(&doc),
        title: element(&doc, "title")?,
        slug: element(&doc, "slug")?,
        body: element(&doc, "body")?,
        category,
        default_category,
        tags,
        count: element(&doc, "word-count")?,
        status: element(&doc, "draft-status")?,
        preview: element(&doc, "preview")?,
        rendered: element(&doc, "rendered")?,
        tools: [
            element(&doc, "bold")?,
            element(&doc, "italic")?,
            element(&doc, "link")?,
        ],
        generation: Cell::default(),
        timer: Cell::default(),
    });
    editor.count_words(&editor.body.value());
    editor.offer_recovery(&doc)?;
    editor.watch_input()?;
    editor.protect_edits(&doc)?;
    let receipt = element::<HtmlInputElement>(&doc, "receipt")?;
    let state = editor.clone();
    listen(&editor.form, "submit", move || {
        let _ = state.track_submission(&receipt);
        // Keep the submitted fields successful while preventing further typing
        // during the navigation. Disabled controls would disappear from the POST.
        let _ = state.form.set_attribute("inert", "");
        let _ = state.form.set_attribute("aria-busy", "true");
    })?;
    let state = editor.clone();
    listen(&editor.window, "pageshow", move || {
        if state.form.has_attribute("aria-busy") {
            let _ = state.form.remove_attribute("inert");
            let _ = state.form.remove_attribute("aria-busy");
        }
    })?;
    let save = element::<HtmlElement>(&doc, "save-draft")?;
    let shortcut = Closure::<dyn FnMut(KeyboardEvent)>::new(move |event: KeyboardEvent| {
        if (event.ctrl_key() || event.meta_key())
            && !event.alt_key()
            && !event.shift_key()
            && event.key().eq_ignore_ascii_case("s")
        {
            event.prevent_default();
            if !event.repeat()
                && !event.is_composing()
                && save.closest("[inert]").ok().flatten().is_none()
            {
                save.click();
            }
        }
    });
    doc.add_event_listener_with_callback("keydown", shortcut.as_ref().unchecked_ref())?;
    shortcut.forget();
    for (tool, (before, after)) in
        editor
            .tools
            .iter()
            .zip([("**", "**"), ("*", "*"), ("[", "](https://)")])
    {
        let state = editor.clone();
        listen(tool, "click", move || {
            let _ = state.wrap(before, after);
        })?;
    }
    let state = editor.clone();
    listen(&editor.preview, "click", move || state.toggle_preview())?;
    editor.form.set_attribute("data-ready", "true")
}
