//! Owner-only partial writes. A missing JSON key preserves the current value.
use super::*;
use axum::{extract::rejection::FormRejection, http::Uri};
use profiles::present;
use rosetta_database::Preferences;

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Changes {
    #[serde(deserialize_with = "present")]
    version: Option<i64>,
    #[serde(deserialize_with = "present")]
    public_profile: Option<bool>,
    #[serde(deserialize_with = "present")]
    show_email: Option<bool>,
    #[serde(deserialize_with = "present")]
    show_posts: Option<bool>,
    #[serde(deserialize_with = "present")]
    show_comments: Option<bool>,
    #[serde(deserialize_with = "present")]
    show_stats: Option<bool>,
    #[serde(deserialize_with = "present")]
    show_social_links: Option<bool>,
    #[serde(deserialize_with = "present")]
    theme: Option<String>,
    #[serde(deserialize_with = "present")]
    notify_by_email: Option<bool>,
}

impl Changes {
    fn merge(self, current: &mut Preferences) -> Result<()> {
        let p = &mut current.privacy;
        p.public_profile = self.public_profile.unwrap_or(p.public_profile);
        p.show_email = self.show_email.unwrap_or(p.show_email);
        p.show_posts = self.show_posts.unwrap_or(p.show_posts);
        p.show_comments = self.show_comments.unwrap_or(p.show_comments);
        p.show_stats = self.show_stats.unwrap_or(p.show_stats);
        p.show_social_links = self.show_social_links.unwrap_or(p.show_social_links);
        current.notify_by_email = self.notify_by_email.unwrap_or(current.notify_by_email);
        if let Some(theme) = self.theme {
            if !matches!(theme.as_str(), "dark" | "light" | "system") {
                return Err(Failure::Invalid);
            }
            current.theme = theme;
        }
        Ok(())
    }
}

async fn update(
    s: &Service,
    headers: &HeaderMap,
    input: Changes,
    legacy: bool,
) -> Result<Preferences> {
    let _guard = s.writes.lock().await;
    let user = s.current(headers).await?;
    if (!legacy && input.version.is_none()) || input.version.is_some_and(|v| v < 0) {
        return Err(Failure::Invalid);
    }
    let current = s.db.preferences(user.id).await?;
    if input.version.is_some_and(|v| v != current.version) {
        return Err(Failure::UserChanged);
    }
    let mut next = current.clone();
    input.merge(&mut next)?;
    if next == current {
        return Ok(current);
    }
    s.db.save_preferences(user.id, &next)
        .await?
        .ok_or(Failure::UserChanged)
}

fn response(uri: &Uri, p: Preferences) -> Response {
    if uri.path().starts_with("/api/v1/") {
        ok(p).into_response()
    } else {
        let mut data = json!(p);
        if let Some(fields) = data.as_object_mut() {
            fields.remove("version");
        }
        Json(data).into_response()
    }
}

pub(super) async fn me(State(s): State<App>, headers: HeaderMap, uri: Uri) -> Result<Response> {
    let user = s.current(&headers).await?;
    Ok(response(&uri, s.db.preferences(user.id).await?))
}

pub(super) async fn save(
    State(s): State<App>,
    headers: HeaderMap,
    uri: Uri,
    Json(input): Json<Changes>,
) -> Result<Response> {
    let p = update(&s, &headers, input, uri.path().starts_with("/api/users/")).await?;
    Ok(response(&uri, p))
}

// Only the switches rendered on this form use browser checkbox semantics.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Controls {
    version: i64,
    #[serde(default)]
    public_profile: bool,
    #[serde(default)]
    show_email: bool,
    #[serde(default)]
    show_posts: bool,
    #[serde(default)]
    show_stats: bool,
    #[serde(default)]
    show_comments: bool,
    #[serde(default)]
    show_social_links: bool,
}

pub(super) async fn form(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    headers: HeaderMap,
    input: std::result::Result<Form<Controls>, FormRejection>,
) -> Result<Response> {
    let result = match input {
        Ok(Form(f)) => {
            update(
                &s,
                &headers,
                Changes {
                    version: Some(f.version),
                    public_profile: Some(f.public_profile),
                    show_email: Some(f.show_email),
                    show_posts: Some(f.show_posts),
                    show_stats: Some(f.show_stats),
                    show_comments: Some(f.show_comments),
                    show_social_links: Some(f.show_social_links),
                    ..Changes::default()
                },
                false,
            )
            .await
        }
        Err(_) => Err(Failure::Invalid),
    };
    match result {
        Ok(p) => Ok(redirect(
            l,
            &format!("/account/settings?preferences={}#privacy", p.version),
        )),
        Err(Failure::Unauthorized) => Ok(redirect(l, "/login")),
        Err(e) => {
            let user = s.current(&headers).await?;
            let profile = s.user_details(user.id).await?;
            let prefs = s.db.preferences(user.id).await?;
            Ok((
                e.details().0,
                Html(s.page(l).settings(
                    &profile,
                    &prefs,
                    &s.db.saved_images(user.id).await?,
                    Some(SettingsNotice::Error(e.message(l))),
                )),
            )
                .into_response())
        }
    }
}
