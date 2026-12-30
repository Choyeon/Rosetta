use super::*;
use rosetta_database::Post;
use rosetta_web::{Draft, ServerDraft};
use sha2::{Digest, Sha256};

pub(super) const PAGE_SIZE: i64 = 20;

#[derive(Deserialize)]
pub(super) struct Pagination {
    #[serde(default = "first_page")]
    pub page: u32,
}

fn first_page() -> u32 {
    1
}

#[derive(Clone, Debug, Deserialize, Hash, PartialEq, Eq)]
pub(super) struct PostQuery {
    #[serde(default = "first_page")]
    pub page: u32,
    pub category: Option<String>,
    pub tag: Option<String>,
}

pub(super) fn filter_slug(value: Option<String>) -> Result<Option<String>> {
    let value = value.filter(|s| !s.is_empty());
    if value.as_deref().is_some_and(|s| !valid_slug(s)) {
        return Err(Failure::InvalidTerm);
    }
    Ok(value)
}

impl PostQuery {
    pub fn normalize(mut self) -> Result<Self> {
        self.category = filter_slug(self.category)?;
        self.tag = filter_slug(self.tag)?;
        Ok(self)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Article {
    pub(super) title: String,
    pub(super) body: String,
    #[serde(default)]
    pub(super) slug: String,
    pub(super) version: Option<String>,
    pub(super) receipt: Option<String>,
    pub(super) category: Option<String>,
    pub(super) tags: Option<Vec<String>>,
    #[serde(default, deserialize_with = "optional_series")]
    pub(super) series_id: Option<Option<i64>>,
    #[serde(default)]
    pub(super) series_order: Option<i64>,
}

// An omitted field keeps a saved choice, while JSON null explicitly unsets it.
pub(super) fn optional_series<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<Option<i64>>, D::Error> {
    Option::<i64>::deserialize(d).map(Some)
}

// Browsers repeat "tags" for each checked box and omit it entirely when
// nothing is checked. A JSON client, in contrast, can omit it to keep tags.
pub(super) type Fields = Vec<(String, String)>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Intent {
    Draft,
    Publish,
}

#[derive(Clone, Copy)]
pub(super) enum Target<'a> {
    New,
    Published(&'a str),
    Draft(&'a str),
}

struct Submission {
    article: Article,
    intent: Intent,
    draft_version: Option<i64>,
    reviewed_version: Option<String>,
}

fn article_form(fields: Fields) -> Result<Submission> {
    let mut input = serde_json::Map::new();
    let mut tags = Vec::new();
    for (key, value) in fields {
        if key == "tags" {
            tags.push(serde_json::Value::String(value));
        } else if input
            .insert(key, serde_json::Value::String(value))
            .is_some()
        {
            return Err(Failure::Invalid);
        }
    }
    if input.contains_key("category") || !tags.is_empty() {
        input.insert("tags".into(), serde_json::Value::Array(tags));
    }
    let mut take = |key: &str| {
        input
            .remove(key)
            .and_then(|v| v.as_str().map(str::to_owned))
    };
    let action = take("intent");
    let draft_version = take("draft_version")
        .map(|v| v.parse::<i64>().map_err(|_| Failure::Invalid))
        .transpose()?;
    let intent = match action.as_deref() {
        Some("draft") => Intent::Draft,
        Some("publish") => Intent::Publish,
        // Retain the v3 form contract, but never publish a stored draft implicitly.
        None if draft_version.is_none() => Intent::Publish,
        None => Intent::Draft,
        _ => return Err(Failure::Invalid),
    };
    let reviewed_version = take("reviewed_version");
    for key in ["series_id", "series_order"] {
        if let Some(value) = input.get_mut(key) {
            let raw = value.as_str().ok_or(Failure::Invalid)?;
            *value = if raw.is_empty() {
                serde_json::Value::Null
            } else {
                json!(raw.parse::<i64>().map_err(|_| Failure::Invalid)?)
            };
        }
    }
    let mut article: Article =
        serde_json::from_value(serde_json::Value::Object(input)).map_err(|_| Failure::Invalid)?;
    article.body = article.body.replace("\r\n", "\n");
    Ok(Submission {
        article,
        intent,
        draft_version,
        reviewed_version,
    })
}

pub(super) fn version(post: &Post) -> String {
    scoped_version(post.generation, content_version(post))
}

// Drafts retain the hash of the text the author reviewed. Bind that hash to
// the current publication when sending it to a client. A stale form must not
// be reusable after deletion and recreation, even for identical content.
pub(super) fn scoped_version(generation: i64, hash: String) -> String {
    if generation == 0 {
        hash // Existing v4 posts and browser draft keys.
    } else {
        format!("{generation}.{hash}")
    }
}

pub(super) fn content_version(post: &Post) -> String {
    let mut hash = Sha256::new();
    hash.update(&post.title);
    hash.update([0]);
    hash.update(&post.body);
    // Preserve v1 draft keys for unclassified articles. Slugs cannot contain NUL.
    if let Some(category) = &post.category {
        hash.update(b"\0category:");
        hash.update(&category.slug);
    }
    for tag in &post.tags {
        hash.update(b"\0tag:");
        hash.update(&tag.slug);
    }
    if let Some(id) = post.series_id {
        hash.update(b"\0series:");
        hash.update(id.to_be_bytes());
        hash.update(post.series_order.to_be_bytes());
    }
    format!("{:x}", hash.finalize())
}

pub(super) fn valid_slug(slug: &str) -> bool {
    slug.len() <= 96
        && slug.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

fn valid_body(body: &str) -> bool {
    !body.trim().is_empty() && !body.contains('\0') && body.chars().count() <= 200_000
}

pub(super) fn offset(page: u32) -> Result<i64> {
    Ok(i64::from(page.checked_sub(1).ok_or(Failure::Missing)?) * PAGE_SIZE)
}

#[derive(Serialize)]
pub(super) struct PostPage {
    pub items: Vec<Post>,
    pub page: u32,
    pub more: bool,
}

impl PostPage {
    pub(super) fn new(mut items: Vec<Post>, page: u32) -> Result<Self> {
        if page > 1 && items.is_empty() {
            return Err(Failure::Missing);
        }
        let more = items.len() > PAGE_SIZE as usize;
        items.truncate(PAGE_SIZE as usize);
        Ok(Self { items, page, more })
    }
}

impl Article {
    pub(super) async fn placement(
        &self,
        db: &Database,
        prior: Option<(Option<i64>, i64)>,
    ) -> Result<Option<rosetta_database::SeriesPlacement>> {
        if self.series_id.is_none() && self.series_order.is_none() {
            return Ok(None);
        }
        let (old, order) = prior.unwrap_or_default();
        let id = self.series_id.unwrap_or(old);
        if let Some(id) = id
            && db.series_by_id(id).await?.is_none()
        {
            return Err(Failure::Invalid);
        }
        Ok(Some(rosetta_database::SeriesPlacement {
            id,
            order: self
                .series_order
                .unwrap_or(if old == id { order } else { 0 }),
        }))
    }

    pub(super) fn validate(&self, slug: &str, intent: Intent) -> Result<()> {
        let title = self.title.trim();
        if (!self.slug.is_empty() && self.slug != slug)
            || title.chars().count() > 200
            || title.chars().any(char::is_control)
            || self.series_order.is_some_and(|order| order < 0)
            || self.body.contains('\0')
            || self.body.chars().count() > 200_000
        {
            return Err(Failure::Invalid);
        }
        let missing_title = title.is_empty();
        let missing_body = self.body.trim().is_empty();
        match intent {
            Intent::Draft if !valid_slug(slug) || (missing_title && missing_body) => {
                return Err(Failure::InvalidDraft);
            }
            Intent::Publish if !valid_slug(slug) || missing_title || missing_body => {
                return Err(Failure::Invalid);
            }
            _ => {}
        }
        if self
            .category
            .as_deref()
            .is_some_and(|s| !s.is_empty() && !valid_slug(s))
            || self
                .tags
                .as_deref()
                .is_some_and(|tags| tags.len() > 100 || tags.iter().any(|s| !valid_slug(s)))
        {
            return Err(Failure::InvalidTerm);
        }
        Ok(())
    }
}

impl Service {
    pub(super) async fn window(
        &self,
        page: u32,
        category: Option<&str>,
        tag: Option<&str>,
    ) -> Result<PostPage> {
        let posts = self
            .db
            .filtered_posts(category, tag, PAGE_SIZE + 1, offset(page)?)
            .await?;
        PostPage::new(posts, page)
    }

    pub(super) async fn check_version(&self, slug: &str, expected: Option<&str>) -> Result<()> {
        if let Some(expected) = expected {
            let post = self.db.post(slug).await?.ok_or(Failure::Missing)?;
            if version(&post) != expected {
                return Err(Failure::Stale);
            }
        }
        Ok(())
    }

    async fn save(
        &self,
        actor: Staff,
        target: Option<&str>,
        form: &Article,
        from_editor: bool,
    ) -> Result<()> {
        let slug = target.unwrap_or(&form.slug);
        form.validate(slug, Intent::Publish)?;
        let title = form.title.trim();
        let category = form.category.as_deref();
        let tags = form.tags.as_deref();
        let _guard = self.staff_lock(actor, target).await?;
        if target.is_some() {
            self.check_version(slug, form.version.as_deref()).await?;
            // This editor was opened before a working copy existed.
            if from_editor && self.db.draft_version(slug).await?.is_some() {
                return Err(Failure::DraftChanged);
            }
        }
        let prior = if target.is_some() && (form.series_order.is_some() || form.series_id.is_some())
        {
            self.db
                .editor_post(slug)
                .await?
                .map(|p| (p.series_id, p.series_order))
        } else {
            None
        };
        let series = form.placement(&self.db, prior).await?;
        let selection = rosetta_database::PostSelection {
            category,
            tags,
            series,
        };
        if !self
            .db
            .save_article(
                target.is_none().then_some(actor.id),
                slug,
                title,
                &form.body,
                selection,
            )
            .await?
        {
            return Err(if target.is_some() {
                Failure::Missing
            } else {
                Failure::Duplicate
            });
        }
        self.changed();
        if target.is_some() {
            self.notify_post(slug, "post.updated");
        } else {
            self.notify_post(slug, "post.created");
            self.notify_post(slug, "post.published");
        }
        Ok(())
    }
}

// Only the JSON list accepts author filters. Keep viewer-sensitive results
// outside the shared HTML document cache and its query keys.
#[derive(Deserialize)]
pub(super) struct AuthorFilter {
    author: Option<String>,
    page_size: Option<i64>,
}

pub(super) async fn list(
    State(s): State<App>,
    headers: HeaderMap,
    uri: axum::http::Uri,
    Query(q): Query<PostQuery>,
    Query(filter): Query<AuthorFilter>,
) -> Result<Response> {
    let q = q.normalize()?;
    if let Some(name) = filter.author {
        return s
            .author_archive(&headers, &uri, q, name, filter.page_size)
            .await;
    }
    if uri.path() == "/api/blog/posts" {
        // Only the legacy author's archive is supported here.
        return Err(Failure::Invalid);
    }
    if q.category.is_none()
        && q.tag.is_none()
        && !headers.contains_key(header::COOKIE)
        && !headers.contains_key(header::AUTHORIZATION)
        && let Some(snapshot) = s.public_clock.snapshot().await
    {
        let bytes = s
            .hot_read(snapshot.revision, public::HotRead::List(q.page), async {
                let page = s.window(q.page, None, None).await?;
                serde_json::to_vec(&ok(page).0)
                    .map(Bytes::from)
                    .map_err(|_| Failure::Internal)
            })
            .await?;
        return Ok(([(header::CONTENT_TYPE, "application/json")], bytes).into_response());
    }
    let posts = s
        .window(q.page, q.category.as_deref(), q.tag.as_deref())
        .await?;
    Ok(ok(posts).into_response())
}

pub(super) async fn create(
    State(s): State<App>,
    actor: Staff,
    Json(form): Json<Article>,
) -> Result<Response> {
    s.save(actor, None, &form, false).await?;
    Ok((Status::CREATED, ok(json!({"slug":form.slug}))).into_response())
}

pub(super) async fn update(
    State(s): State<App>,
    actor: Staff,
    Path(slug): Path<String>,
    Json(form): Json<Article>,
) -> Result<Response> {
    s.save(actor, Some(&slug), &form, false).await?;
    Ok(ok(json!({"slug":slug})).into_response())
}

pub(super) async fn preview(_actor: Staff, body: String) -> Result<Html<String>> {
    if !valid_body(&body) {
        return Err(Failure::Invalid);
    }
    Ok(Html(rosetta_web::markdown(&body)))
}

pub(super) async fn dashboard(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Query(q): Query<Pagination>,
) -> Result<Response> {
    let items =
        s.db.filtered_posts_for(actor.scope(), None, None, PAGE_SIZE + 1, offset(q.page)?)
            .await?;
    let posts = PostPage::new(items, q.page)?;
    let total = s.db.post_count_for(actor.scope()).await?;
    let count = s.db.draft_count_for(actor.scope()).await?;
    Ok(Html(
        s.page(l)
            .dashboard(&posts.items, total, q.page, posts.more, count),
    )
    .into_response())
}

pub(super) async fn editor(
    s: &Service,
    actor: Staff,
    l: Lang,
    draft: Draft<'_>,
) -> Result<Html<String>> {
    let categories = s.db.terms(Kind::Category).await?;
    let tags = s.db.terms(Kind::Tag).await?;
    Ok(Html(s.page(l).editor(Draft {
        editor_id: actor.id,
        series: &s.db.series_list(false).await?,
        categories: &categories,
        tags: &tags,
        ..draft
    })))
}

pub(super) async fn new_post(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
) -> Result<Html<String>> {
    editor(&s, actor, l, Draft::default()).await
}

pub(super) async fn edit_post(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Path(slug): Path<String>,
) -> Result<Response> {
    let _guard = s.staff_lock(actor, Some(&slug)).await?;
    if s.db.draft_version(&slug).await?.is_some() {
        return Ok(redirect(l, &format!("/admin/drafts/{slug}/edit")));
    }
    let Some(post) = s.db.post(&slug).await? else {
        return Ok(public::not_found(&s, l));
    };
    let selected_tags = post
        .tags
        .iter()
        .map(|tag| tag.slug.clone())
        .collect::<Vec<_>>();
    Ok(editor(
        &s,
        actor,
        l,
        Draft {
            title: &post.title,
            body: &post.body,
            slug: &post.slug,
            version: &version(&post),
            editing: true,
            selected_category: post.category.as_ref().map_or("", |term| &term.slug),
            series_id: post.series_id,
            series_order: post.series_order,
            selected_tags: &selected_tags,
            ..Default::default()
        },
    )
    .await?
    .into_response())
}

pub(super) async fn save_form(
    s: &Service,
    actor: Staff,
    l: Lang,
    target: Target<'_>,
    fields: Fields,
) -> Result<Response> {
    let Submission {
        article: form,
        intent,
        draft_version,
        reviewed_version,
    } = article_form(fields)?;
    let slug = match target {
        Target::New => &form.slug,
        Target::Published(slug) | Target::Draft(slug) => slug,
    };
    let base = form.version.as_deref().filter(|v| !v.is_empty());
    let result = match (target, intent) {
        (Target::Draft(_), _) => {
            let expected = draft_version.ok_or(Failure::Invalid)?;
            match intent {
                Intent::Draft => s
                    .save_draft(
                        actor,
                        slug,
                        &form,
                        Some(expected),
                        reviewed_version.as_deref(),
                    )
                    .await
                    .map(|_| ()),
                Intent::Publish => s.publish_draft(actor, slug, expected, Some(&form)).await,
            }
        }
        _ if draft_version.is_some() || reviewed_version.is_some() => Err(Failure::Invalid),
        (Target::Published(_), _) if base.is_none() => Err(Failure::Stale),
        (Target::New, _) if base.is_some() => Err(Failure::Invalid),
        (_, Intent::Draft) => s
            .save_draft(actor, slug, &form, None, base)
            .await
            .map(|_| ()),
        (Target::New, Intent::Publish) => s.save(actor, None, &form, true).await,
        (Target::Published(_), Intent::Publish) => s.save(actor, Some(slug), &form, true).await,
    };
    Ok(match result {
        Ok(()) => {
            let mut path = match intent {
                Intent::Draft => format!("/admin/drafts/{slug}/edit"),
                Intent::Publish => "/admin".into(),
            };
            if let Some(id) = form
                .receipt
                .filter(|r| r.len() == 32 && r.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                path.push_str("?saved=");
                path.push_str(&id);
            }
            redirect(l, &path)
        }
        Err(e) => {
            // Keep the submitted version on conflicts. A stale form must never
            // silently acquire permission to replace a newer draft on retry.
            let current = if matches!(target, Target::Draft(_)) && base.is_some() {
                let _guard = s.staff_lock(actor, Some(slug)).await?;
                s.db.editor_post(slug).await?
            } else {
                None
            };
            let hash = current.as_ref().map(version);
            let conflict = current
                .as_ref()
                .zip(hash.as_deref())
                .filter(|(_, v)| Some(*v) != base);
            let server = match target {
                Target::Draft(_) => draft_version.map(|version| ServerDraft {
                    version,
                    saved_at: None,
                    conflict,
                }),
                _ => None,
            };
            let draft = Draft {
                title: &form.title,
                body: &form.body,
                slug,
                version: base.unwrap_or_default(),
                withdrawn: current.as_ref().is_some_and(|post| post.withdrawn),
                editing: matches!(target, Target::Published(_))
                    || (server.is_some() && base.is_some()),
                server,
                error: Some(e.message(l)),
                selected_category: form.category.as_deref().unwrap_or_default(),
                series_id: form.series_id.flatten(),
                series_order: form.series_order.unwrap_or_default(),
                selected_tags: form.tags.as_deref().unwrap_or_default(),
                ..Default::default()
            };
            (e.details().0, editor(s, actor, l, draft).await?).into_response()
        }
    })
}

pub(super) async fn create_form(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Form(form): Form<Fields>,
) -> Result<Response> {
    save_form(&s, actor, l, Target::New, form).await
}

pub(super) async fn update_form(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Path(slug): Path<String>,
    Form(form): Form<Fields>,
) -> Result<Response> {
    save_form(&s, actor, l, Target::Published(&slug), form).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_are_canonical_url_components() {
        assert!(valid_slug("rust-2026"));
        for invalid in [
            "",
            "-",
            "a-",
            "-b",
            "one--two",
            "a b",
            "a/b",
            "a?b",
            "A",
            "..",
            &"z".repeat(97),
        ] {
            assert!(!valid_slug(invalid));
        }
    }
}
