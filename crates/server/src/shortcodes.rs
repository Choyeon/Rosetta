//! Fixed, allowlisted templates. Only the source and description are persisted.
//! Every load validates the source again. Rendering uses an immutable snapshot
//! and has no access to the database, files, network or plugin callbacks.

use super::*;
mod page;
pub(super) use page::routes;
use std::collections::BTreeMap;

const MAX_RENDER_CHARS: usize = 200_000;
const MAX_TAG_CHARS: usize = 50;
const MAX_REPLACEMENT_CHARS: usize = 50_000;
const MAX_NESTING_DEPTH: usize = 32;

const SAFE_TAGS: &[&str] = &[
    "a",
    "b",
    "blockquote",
    "br",
    "code",
    "div",
    "em",
    "i",
    "li",
    "ol",
    "p",
    "pre",
    "small",
    "span",
    "strong",
    "u",
    "ul",
];
const SAFE_ATTRIBUTES: &[&str] = &["class", "id", "title", "rel", "target", "alt", "href"];

const STORAGE_KEY: &str = "shortcode_templates";
const MAX_REGISTRY_BYTES: usize = 1_048_576;
const MAX_TEMPLATES: usize = 256;

#[derive(Serialize, Deserialize)]
struct Template {
    replacement: String,
    description: Option<String>,
    #[serde(skip)]
    html: String,
}

#[derive(Clone, Default)]
pub(super) struct Registry {
    templates: BTreeMap<String, Arc<Template>>,
}

#[derive(Deserialize)]
struct RenderRequest {
    content: String,
}

#[derive(Deserialize)]
struct PreviewRequest {
    content: String,
    #[serde(default)]
    context: Option<serde_json::Map<String, serde_json::Value>>,
}

#[derive(Deserialize)]
struct RegisterRequest {
    tag: String,
    replacement: String,
    description: Option<String>,
}

#[derive(Serialize)]
struct RenderData {
    rendered: String,
    original_length: usize,
    rendered_length: usize,
}

#[derive(Serialize)]
struct Definition {
    tag: String,
    has_paired: bool,
    description: Option<String>,
    plugin: Option<String>,
    template: bool,
    replacement: String,
}

#[derive(Serialize)]
struct ListData {
    count: usize,
    items: Vec<Definition>,
    persisted: usize,
}

#[derive(Serialize)]
struct DeleteData {
    tag: String,
    action: &'static str,
    was_registered: bool,
    was_persisted: bool,
}

#[derive(Debug)]
struct OpenTag<'a> {
    name: &'a str,
    attrs: BTreeMap<String, String>,
    self_closing: bool,
}

impl Registry {
    pub(super) async fn load(db: &Database) -> anyhow::Result<Self> {
        let mut registry = Self::default();
        if let Some((_, raw)) = db
            .seo_settings()
            .await?
            .into_iter()
            .find(|(k, _)| k == STORAGE_KEY)
        {
            ensure!(
                raw.len() <= MAX_REGISTRY_BYTES,
                "shortcode registry too large"
            );
            // A malformed entry must never become trusted markup. Do not
            // silently overwrite malformed storage with an empty registry.
            for (tag, spec) in serde_json::from_str::<BTreeMap<String, Template>>(&raw)? {
                registry
                    .register(tag, spec.replacement, spec.description)
                    .map_err(|_| anyhow::anyhow!("invalid stored shortcode"))?;
            }
        }
        Ok(registry)
    }

    fn register(
        &mut self,
        tag: String,
        replacement: String,
        description: Option<String>,
    ) -> Result<()> {
        if !valid_tag(&tag)
            || (self.templates.len() >= MAX_TEMPLATES && !self.templates.contains_key(&tag))
            || replacement.chars().count() > MAX_REPLACEMENT_CHARS
            || description
                .as_ref()
                .is_some_and(|value| value.chars().count() > 200)
        {
            return Err(Failure::Invalid);
        }
        let html = sanitize_template(&replacement).ok_or(Failure::Invalid)?;
        self.templates.insert(
            tag,
            Arc::new(Template {
                replacement,
                description,
                html,
            }),
        );
        Ok(())
    }

    fn remove(&mut self, tag: &str) -> bool {
        self.templates.remove(tag).is_some()
    }

    fn definitions(&self) -> ListData {
        let items = self
            .templates
            .iter()
            .map(|(tag, template)| Definition {
                tag: tag.clone(),
                has_paired: true,
                description: template.description.clone(),
                plugin: None,
                template: true,
                replacement: template.replacement.clone(),
            })
            .collect::<Vec<_>>();
        ListData {
            count: items.len(),
            persisted: items.len(),
            items,
        }
    }
}

pub(super) fn api() -> Router<App> {
    Router::new()
        .route("/api/shortcodes/render", post(render))
        .route("/api/admin/shortcodes", get(list).post(preview))
        .route("/api/admin/shortcodes/register", post(register))
        .route("/api/admin/shortcodes/{tag}", axum::routing::delete(remove))
}

enum Change<'a> {
    Save(&'a RegisterRequest),
    Remove(&'a str),
}

impl Service {
    fn registry(&self) -> Registry {
        self.shortcodes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    async fn change_shortcode(
        &self,
        actor: Staff,
        headers: &HeaderMap,
        change: Change<'_>,
    ) -> Result<(Registry, bool)> {
        let _guard = self.active_staff_lock(actor, headers).await?;
        let mut next = self.registry();
        match change {
            Change::Save(input) => next.register(
                input.tag.clone(),
                input.replacement.clone(),
                input.description.clone(),
            )?,
            Change::Remove(tag) => {
                if !valid_tag(tag) {
                    return Err(Failure::Invalid);
                }
                if !next.remove(tag) {
                    return Ok((next, false));
                }
            }
        }
        let stored = next
            .templates
            .iter()
            .map(|(tag, t)| (tag, t.as_ref()))
            .collect::<BTreeMap<_, _>>();
        let raw = serde_json::to_string(&stored).map_err(|_| Failure::Internal)?;
        if raw.len() > MAX_REGISTRY_BYTES {
            return Err(Failure::Invalid);
        }
        self.save_config(&BTreeMap::from([(STORAGE_KEY.into(), raw)]))
            .await?;
        *self
            .shortcodes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = next.clone();
        self.changed();
        Ok((next, true))
    }
}

fn response(data: impl Serialize, message: &str) -> Json<serde_json::Value> {
    Json(json!({"success":true, "message":message, "data":data}))
}

async fn render(
    State(s): State<App>,
    Json(payload): Json<RenderRequest>,
) -> Result<Json<serde_json::Value>> {
    Ok(response(render_response(&s, &payload.content)?, "渲染完成"))
}

async fn preview(
    State(s): State<App>,
    _actor: Staff,
    Json(payload): Json<PreviewRequest>,
) -> Result<Json<serde_json::Value>> {
    // Only plugin handlers consumed context in the old implementation.
    let _ = payload.context;
    Ok(response(render_response(&s, &payload.content)?, "渲染完成"))
}

async fn list(State(s): State<App>, _actor: Staff) -> Result<Json<serde_json::Value>> {
    Ok(response(s.registry().definitions(), "获取成功"))
}

async fn register(
    State(s): State<App>,
    actor: Staff,
    headers: HeaderMap,
    Json(payload): Json<RegisterRequest>,
) -> Result<Json<serde_json::Value>> {
    let (registry, _) = s
        .change_shortcode(actor, &headers, Change::Save(&payload))
        .await?;
    Ok(response(
        registry.definitions(),
        &format!("已注册短代码 {}", payload.tag),
    ))
}

async fn remove(
    State(s): State<App>,
    actor: Staff,
    headers: HeaderMap,
    Path(tag): Path<String>,
) -> Result<Json<serde_json::Value>> {
    let (_, existed) = s
        .change_shortcode(actor, &headers, Change::Remove(&tag))
        .await?;
    let action = if existed { "已注销" } else { "不存在" };
    let message = format!("短代码 {tag} {action}");
    Ok(response(
        DeleteData {
            tag,
            action: "unregister",
            was_registered: existed,
            was_persisted: existed,
        },
        &message,
    ))
}

fn render_response(s: &Service, content: &str) -> Result<RenderData> {
    let original_length = content.chars().count();
    if original_length > MAX_RENDER_CHARS {
        return Err(Failure::Invalid);
    }
    let rendered = render_text(content, &s.registry().templates)?;
    Ok(RenderData {
        original_length,
        rendered_length: rendered.chars().count(),
        rendered,
    })
}

fn valid_tag(tag: &str) -> bool {
    let mut chars = tag.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    tag.chars().count() <= MAX_TAG_CHARS
        && (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
}

fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

fn parse_attributes(raw: &str, strict_markup: bool) -> Option<BTreeMap<String, String>> {
    let mut attrs = BTreeMap::new();
    let mut rest = raw.trim();
    while !rest.is_empty() {
        let key_len = rest
            .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '-'))
            .unwrap_or(rest.len());
        if key_len == 0 {
            return None;
        }
        let key = &rest[..key_len];
        rest = rest[key_len..].trim_start();
        let Some(tail) = rest.strip_prefix('=') else {
            if strict_markup {
                return None;
            }
            if !matches!(key, "ctx" | "_content" | "content") {
                attrs.insert(key.to_owned(), "True".to_owned());
            }
            continue;
        };
        rest = tail.trim_start();
        let value = if let Some(quote @ ('"' | '\'')) = rest.chars().next() {
            rest = &rest[1..];
            let mut value = String::new();
            loop {
                let ch = rest.chars().next()?;
                rest = &rest[ch.len_utf8()..];
                if ch == quote {
                    break;
                }
                if !strict_markup && ch == '\\' && quote == '"' && rest.starts_with(['"', '\\']) {
                    value.push(rest.chars().next()?);
                    rest = &rest[1..];
                } else {
                    value.push(ch);
                }
            }
            value
        } else {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let value = rest[..end].to_owned();
            rest = &rest[end..];
            value
        };
        if strict_markup {
            if value.contains(['<', '>', '`', '{', '}']) || value.contains(char::is_control) {
                return None;
            }
            attrs.insert(key.to_ascii_lowercase(), value);
        } else if !matches!(key, "ctx" | "_content" | "content") {
            attrs.insert(key.to_owned(), escape_html(&value));
        }
        rest = rest.trim_start();
    }
    Some(attrs)
}

fn safe_href(value: &str) -> bool {
    !value.contains('\\')
        && !value.starts_with("//")
        && (value.starts_with('/')
            || value.starts_with('#')
            || value.starts_with("https://")
            || value.starts_with("http://")
            || value.starts_with("mailto:"))
}

fn sanitize_tag(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if let Some(closing) = trimmed.strip_prefix('/') {
        let closing = closing.trim();
        if !closing.is_empty()
            && !closing.contains(char::is_whitespace)
            && SAFE_TAGS.contains(&closing)
        {
            return Some(format!("</{closing}>"));
        }
        return None;
    }
    let self_closing = trimmed.ends_with('/');
    let body = trimmed.trim_end_matches('/').trim_end();
    let name_len = body.find(char::is_whitespace).unwrap_or(body.len());
    let name = body[..name_len].to_ascii_lowercase();
    if !SAFE_TAGS.contains(&name.as_str()) {
        return None;
    }
    let attrs = parse_attributes(body[name_len..].trim(), true)?;
    let mut output = format!("<{name}");
    for (key, value) in attrs {
        if !SAFE_ATTRIBUTES.contains(&key.as_str()) || key == "href" && !safe_href(&value) {
            return None;
        }
        output.push_str(&format!(" {key}=\"{}\"", escape_html(&value)));
    }
    output.push('>');
    if self_closing && name != "br" {
        return None;
    }
    Some(output)
}

fn sanitize_template(input: &str) -> Option<String> {
    let mut output = String::with_capacity(input.len());
    let mut cursor = 0;
    while let Some(relative) = input[cursor..].find('<') {
        let start = cursor + relative;
        output.push_str(&input[cursor..start]);
        let end = input[start + 1..].find('>')? + start + 1;
        output.push_str(&sanitize_tag(&input[start + 1..end])?);
        cursor = end + 1;
    }
    output.push_str(&input[cursor..]);
    Some(output)
}

fn parse_open(token: &str) -> Option<OpenTag<'_>> {
    let trimmed = token.trim();
    if trimmed.is_empty() || trimmed.starts_with('/') {
        return None;
    }
    let self_closing = trimmed.ends_with('/');
    let body = trimmed.trim_end_matches('/').trim_end();
    let name_len = body.find(char::is_whitespace).unwrap_or(body.len());
    let name = &body[..name_len];
    if !valid_tag(name) {
        return None;
    }
    Some(OpenTag {
        name,
        attrs: parse_attributes(body[name_len..].trim(), false)?,
        self_closing,
    })
}

// Index matching pairs once, including same-name nesting. A long sequence
// of unmatched opening tags must not rescan the remaining input per tag.
fn pairs(
    text: &str,
    templates: &BTreeMap<String, Arc<Template>>,
) -> BTreeMap<usize, (usize, usize)> {
    let mut stacks = BTreeMap::<&str, Vec<usize>>::new();
    let mut pairs = BTreeMap::new();
    let mut cursor = 0;
    while let Some(relative) = text[cursor..].find('[') {
        let start = cursor + relative;
        let Some(end) = text[start + 1..].find(']').map(|i| start + 1 + i) else {
            break;
        };
        let token = text[start + 1..end].trim();
        if let Some(close) = token.strip_prefix('/') {
            if let Some(open) = stacks.get_mut(close.trim()).and_then(Vec::pop) {
                pairs.insert(open, (start, end + 1));
            }
        } else if !token.ends_with('/') {
            let name = token.split_whitespace().next().unwrap_or_default();
            if templates.contains_key(name) {
                stacks.entry(name).or_default().push(start);
            }
        }
        cursor = end + 1;
    }
    pairs
}

const MAX_OUTPUT_BYTES: usize = 6 * MAX_RENDER_CHARS;

fn append(out: &mut String, part: &str) -> Result<()> {
    if part.len() > MAX_OUTPUT_BYTES - out.len() {
        return Err(Failure::Invalid);
    }
    out.push_str(part);
    Ok(())
}

fn apply_template(
    out: &mut String,
    template: &str,
    attrs: &BTreeMap<String, String>,
    content: &str,
) -> Result<()> {
    let mut rest = template;
    while let Some((prefix, tail)) = rest.split_once('{') {
        let Some((key, suffix)) = tail.split_once('}') else {
            break;
        };
        append(out, prefix)?;
        match key {
            "content" => append(out, content)?,
            _ => append(
                out,
                attrs.get(key).map_or(
                    &rest[prefix.len()..rest.len() - suffix.len()],
                    String::as_str,
                ),
            )?,
        }
        rest = suffix;
    }
    append(out, rest)
}

struct Renderer<'a> {
    templates: &'a BTreeMap<String, Arc<Template>>,
    pairs: BTreeMap<usize, (usize, usize)>,
    budget: usize,
}

fn render_text(text: &str, templates: &BTreeMap<String, Arc<Template>>) -> Result<String> {
    Renderer {
        templates,
        pairs: pairs(text, templates),
        budget: 8 * MAX_OUTPUT_BYTES,
    }
    .range(text, 0, 0)
}

impl Renderer<'_> {
    fn range(&mut self, text: &str, offset: usize, depth: usize) -> Result<String> {
        if depth >= MAX_NESTING_DEPTH {
            return Ok(escape_html(text));
        }
        let mut out = String::with_capacity(text.len());
        let mut cursor = 0;
        while let Some(relative) = text[cursor..].find('[') {
            let start = cursor + relative;
            let Some(end) = text[start + 1..].find(']').map(|i| start + 1 + i) else {
                break;
            };
            append(&mut out, &escape_html(&text[cursor..start]))?;
            cursor = end + 1;
            if let Some(open) = parse_open(&text[start + 1..end])
                && let Some(template) = self.templates.get(open.name)
            {
                let content = if open.self_closing {
                    String::new()
                } else if let Some(&(close, after)) = self.pairs.get(&(offset + start))
                    && after <= offset + text.len()
                {
                    let body =
                        self.range(&text[cursor..close - offset], offset + cursor, depth + 1)?;
                    cursor = after - offset;
                    body
                } else {
                    append(&mut out, &escape_html(&text[start..cursor]))?;
                    continue;
                };
                // Empty substitutions also cost work even if they add no bytes.
                self.budget = self
                    .budget
                    .checked_sub(template.html.len())
                    .ok_or(Failure::Invalid)?;
                apply_template(&mut out, &template.html, &open.attrs, &content)?;
            } else {
                append(&mut out, &escape_html(&text[start..cursor]))?;
            }
        }
        append(&mut out, &escape_html(&text[cursor..]))?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn revalidation_refuses_unsafe_stored_markup_and_forged_compiled_fields()
    -> anyhow::Result<()> {
        let db = Database::connect("sqlite::memory:").await?;
        for (raw, expected) in [
            (json!({"tag":{"replacement":"<script>bad</script>"}}), false),
            (
                json!({"tag":{"replacement":"ok","html":"<script>bad</script>"}}),
                true,
            ),
        ] {
            db.save_seo_settings(&BTreeMap::from([(STORAGE_KEY.into(), raw.to_string())]))
                .await?;
            let loaded = Registry::load(&db).await;
            assert_eq!(loaded.is_ok(), expected);
            if let Ok(registry) = loaded {
                assert_eq!(render_text("[tag /]", &registry.templates).unwrap(), "ok");
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn revoked_staff_cannot_publish_a_queued_registration() -> anyhow::Result<()> {
        use axum::extract::FromRequestParts;
        let db = Database::connect("sqlite::memory:").await?;
        db.install("Test", "owner", "fixture").await?;
        let user = db
            .create_user("staff", "fixture", Role::Admin, true)
            .await?
            .unwrap();
        let s = Arc::new(Service::new(
            db,
            String::new(),
            OnceLock::from("Test".to_owned()),
            tokio::sync::broadcast::channel(1).0,
        ));
        let session = s.sessions.create(rosetta_auth::Identity {
            id: user.id,
            version: user.session_version,
        });
        let (mut parts, _) = Request::new(axum::body::Body::empty()).into_parts();
        parts.headers.insert(
            header::COOKIE,
            format!("rosetta_session={session}").parse()?,
        );
        let actor = Staff::from_request_parts(&mut parts, &s).await.unwrap();
        let input = RegisterRequest {
            tag: "queued".into(),
            replacement: "ok".into(),
            description: None,
        };
        let lock = s.writes.lock().await;
        let pending = s.change_shortcode(actor, &parts.headers, Change::Save(&input));
        tokio::pin!(pending);
        tokio::select! { biased;
            _=&mut pending=>panic!("skipped staff lock"),
            _=std::future::ready(())=>{}
        }
        s.sessions.revoke(accounts::session(&parts.headers));
        drop(lock);
        assert!(matches!(pending.await, Err(Failure::Unauthorized)));
        assert!(s.registry().templates.is_empty());
        assert!(Registry::load(&s.db).await?.templates.is_empty());
        Ok(())
    }

    #[test]
    fn template_rejects_script_and_javascript_markup() {
        assert!(sanitize_template("<script>alert(1)</script>").is_none());
        assert!(sanitize_template("<a href=\"javascript:alert(1)\">x</a>").is_none());
    }

    #[test]
    fn renderer_keeps_unknown_tags_and_escapes_plain_text() {
        let mut registry = Registry::default();
        registry
            .register("box".into(), "<strong>{content}</strong>".into(), None)
            .unwrap();
        assert_eq!(
            render_text(
                "<em>x</em> [unknown /] [box]a < b[/box]",
                &registry.templates
            )
            .unwrap(),
            "&lt;em&gt;x&lt;/em&gt; [unknown /] <strong>a &lt; b</strong>"
        );
    }

    #[test]
    fn registry_state_does_not_cross_instance_boundaries() {
        let mut first = Registry::default();
        first.register("x".into(), "one".into(), None).unwrap();
        let second = Registry::default();
        assert_eq!(render_text("[x /]", &first.templates).unwrap(), "one");
        assert_eq!(render_text("[x /]", &second.templates).unwrap(), "[x /]");
    }

    #[test]
    fn paired_nesting_is_bounded_and_unknown_or_unmatched_text_survives() {
        let mut r = Registry::default();
        r.register("b".into(), "<b>{content}</b>".into(), None)
            .unwrap();
        r.register("i".into(), "<i>{content}</i>".into(), None)
            .unwrap();
        let render = |s| render_text(s, &r.templates).unwrap();
        assert_eq!(
            render("[] [b][b][i]字&[/i][/b][b /][/b][b]"),
            "[] <b><b><i>字&amp;</i></b><b></b></b>[b]"
        );
        let deep = format!("{}<x>{}", "[b]".repeat(33), "[/b]".repeat(33));
        assert_eq!(
            render(&deep),
            format!("{}[b]&lt;x&gt;[/b]{}", "<b>".repeat(32), "</b>".repeat(32))
        );
        let unmatched = "[b]".repeat(60_000);
        assert_eq!(render(&unmatched), unmatched);
    }

    #[test]
    fn interpolation_is_single_pass_and_reserved_values_are_not_attributes() {
        let mut r = Registry::default();
        r.register(
            "tag".into(),
            "{who}|{Name}|{flag}|{ctx}|{_content}|{content}|{missing}".into(),
            None,
        )
        .unwrap();
        let source = r#"[tag who="<x> & \"{Name}\"" Name='A B' flag ctx=bad content=bad _content=bad]text[/tag]"#;
        assert_eq!(
            render_text(source, &r.templates).unwrap(),
            "&lt;x&gt; &amp; &quot;{Name}&quot;|A B|True|{ctx}|{_content}|text|{missing}"
        );
        assert_eq!(
            sanitize_template("<a href='/posts' title='A & B'>ok</a>").unwrap(),
            r#"<a href="/posts" title="A &amp; B">ok</a>"#
        );
        for html in [
            "<img>",
            "<a href='//example.invalid'>",
            "<a href='{url}'>",
            "<b title='{content}'>",
            "<x",
            "<span style='color:red'>",
        ] {
            assert!(sanitize_template(html).is_none());
        }
    }

    #[test]
    fn rejects_multiplicative_expansion_and_preserves_capacity_for_overwrites() {
        let mut r = Registry::default();
        r.register("repeat".into(), "{content}{content}".into(), None)
            .unwrap();
        let input = format!("{}x{}", "[repeat]".repeat(24), "[/repeat]".repeat(24));
        assert!(matches!(
            render_text(&input, &r.templates),
            Err(Failure::Invalid)
        ));
        for i in 1..MAX_TEMPLATES {
            r.register(format!("x{i}"), String::new(), None).unwrap();
        }
        assert!(r.register("overflow".into(), String::new(), None).is_err());
        r.register("repeat".into(), "ok".into(), None).unwrap();
        assert_eq!(render_text("[repeat /]", &r.templates).unwrap(), "ok");
    }
}
