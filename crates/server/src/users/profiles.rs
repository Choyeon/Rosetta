//! Account settings and owner edits share one field policy and one conditional write.
use super::*;
use axum::{extract::rejection::FormRejection, http::Uri};
use rosetta_database::{ProfileConflict, UserProfile};
use serde::Deserializer;

#[derive(Clone, Copy)]
enum Target {
    Mine,
    Managed(i64),
}

// A missing key leaves the stored value alone. Only nullable text accepts
// explicit null, which means the same thing as clearing a native text control.
pub(super) fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}
fn clearable<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Option<String>, D::Error> {
    Ok(Some(Option::<String>::deserialize(d)?.unwrap_or_default()))
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, default)]
pub(super) struct Changes {
    #[serde(deserialize_with = "present")]
    version: Option<i64>,
    #[serde(deserialize_with = "present")]
    username: Option<String>,
    #[serde(deserialize_with = "present")]
    email: Option<String>,
    #[serde(deserialize_with = "clearable")]
    nickname: Option<String>,
    #[serde(deserialize_with = "clearable")]
    bio: Option<String>,
    #[serde(deserialize_with = "clearable")]
    website: Option<String>,
    #[serde(deserialize_with = "clearable")]
    github: Option<String>,
    #[serde(deserialize_with = "clearable")]
    qq: Option<String>,
    #[serde(deserialize_with = "clearable")]
    avatar: Option<String>,
    #[serde(deserialize_with = "clearable")]
    cover_image: Option<String>,
    #[serde(deserialize_with = "present")]
    avatar_source: Option<String>,
    #[serde(deserialize_with = "present")]
    role: Option<String>,
    #[serde(deserialize_with = "present")]
    is_staff: Option<bool>,
    #[serde(deserialize_with = "present")]
    is_active: Option<bool>,
    #[serde(deserialize_with = "present")]
    is_banned: Option<bool>,
}

fn text(value: &str, limit: usize, multiline: bool) -> Result<Option<String>> {
    let value = value.replace("\r\n", "\n");
    if value.chars().count() > limit
        || value.contains(['<', '>'])
        || value
            .chars()
            .any(|c| c.is_control() && !(multiline && c == '\n'))
    {
        return Err(Failure::InvalidProfile);
    }
    let trimmed = value.trim();
    Ok((!trimmed.is_empty()).then(|| trimmed.to_owned()))
}

pub(crate) fn link(raw: &str, media: bool) -> Result<Option<String>> {
    let limit = if media { 500 } else { 200 };
    let Some(mut value) = text(raw, limit, false)? else {
        return Ok(None);
    };
    if value.contains('\\') || value.chars().any(char::is_whitespace) {
        return Err(Failure::InvalidLink);
    }
    if media && value.starts_with("/media/") {
        return Ok(Some(value));
    }
    if !media && !value.contains("://") && !value.starts_with('/') {
        value.insert_str(0, "https://");
    }
    let parsed = Url::parse(&value).map_err(|_| Failure::InvalidLink)?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || !value.contains("://")
        || value.chars().count() > limit
    {
        return Err(Failure::InvalidLink);
    }
    Ok(Some(value))
}

pub(crate) fn email(raw: &str) -> Result<String> {
    let value = text(raw, 254, false)?.ok_or(Failure::InvalidEmail)?;
    let (local, domain) = value.split_once('@').ok_or(Failure::InvalidEmail)?;
    if local.is_empty()
        || domain.contains('@')
        || value.chars().any(char::is_whitespace)
        || !domain
            .split_once('.')
            .is_some_and(|(name, tld)| !name.is_empty() && !tld.is_empty())
    {
        return Err(Failure::InvalidEmail);
    }
    Ok(value)
}

impl Changes {
    // Keep ordinary edits available for correction. Never pair stale input with
    // a fresh version, or change the account label on adjacent access forms.
    pub(super) fn refill(&self, p: &mut UserProfile) {
        if self.version != Some(p.user.version) {
            return;
        }
        for (field, submitted) in [
            (&mut p.user.nickname, &self.nickname),
            (&mut p.bio, &self.bio),
            (&mut p.website, &self.website),
            (&mut p.github, &self.github),
            (&mut p.qq, &self.qq),
        ] {
            if submitted.is_some() {
                field.clone_from(submitted);
            }
        }
        if let Some(source) = &self.avatar_source {
            p.avatar_source.clone_from(source);
        }
        // A rejected URL must never turn into a preview of someone else's image.
        for (field, submitted) in [
            (&mut p.avatar, &self.avatar),
            (&mut p.cover_image, &self.cover_image),
        ] {
            if let Some(url) = submitted
                && !Avatar.matches(url.trim())
                && !Cover.matches(url.trim())
            {
                field.clone_from(submitted);
            }
        }
    }

    fn apply(&self, p: &mut UserProfile, target: Target, actor: i64) -> Result<()> {
        let u = &mut p.user;
        let access = self.role.is_some()
            || self.is_active.is_some()
            || self.is_banned.is_some()
            || self.is_staff.is_some();
        if matches!(target, Target::Mine)
            && (access || self.username.is_some() || self.email.is_some())
        {
            return Err(Failure::Invalid);
        }
        if access {
            if actor == u.id {
                if self.role.as_deref().is_some_and(|r| r != u.role.key())
                    || self.is_staff.is_some_and(|v| v != u.role.staff())
                    || self.is_active.is_some_and(|v| v != u.is_active)
                    || self.is_banned.is_some_and(|v| v != u.is_banned)
                {
                    return Err(Failure::SelfChange);
                }
            } else {
                if let Some(name) = &self.role {
                    u.role = role(name)?;
                }
                if self.is_staff.is_some_and(|v| v != u.role.staff()) {
                    return Err(Failure::Invalid);
                }
                u.is_active = self.is_active.unwrap_or(u.is_active);
                u.is_banned = self.is_banned.unwrap_or(u.is_banned);
            }
        }
        if let Some(value) = &self.username {
            u.username = text(value, 64, false)?.ok_or(Failure::Invalid)?;
        }
        if let Some(value) = &self.email {
            u.email = Some(email(value)?);
        }
        if let Some(value) = &self.nickname {
            u.nickname = text(value, 50, false)?;
        }
        if let Some(value) = &self.bio {
            p.bio = text(value, 500, true)?;
        }
        if let Some(value) = &self.qq {
            p.qq = text(value, 20, false)?;
        }
        if let Some(value) = &self.website {
            p.website = link(value, false)?;
        }
        if let Some(value) = &self.github {
            p.github = link(value, false)?;
        }
        if let Some(value) = &self.avatar {
            p.avatar = link(value, true)?;
        }
        if let Some(value) = &self.cover_image {
            p.cover_image = link(value, true)?;
        }
        if let Some(source) = &self.avatar_source {
            if !matches!(
                source.as_str(),
                "auto" | "custom" | "github" | "qq" | "gravatar"
            ) {
                return Err(Failure::Invalid);
            }
            p.avatar_source.clone_from(source);
        }
        Ok(())
    }
}

impl Service {
    pub(super) async fn user_details(&self, id: i64) -> Result<UserProfile> {
        self.db.user_profile(id).await?.ok_or(Failure::Missing)
    }

    async fn save_details(
        &self,
        headers: &HeaderMap,
        target: Target,
        input: &Changes,
        legacy: bool,
    ) -> Result<UserProfile> {
        let actor = self.current(headers).await?;
        let id = match target {
            Target::Mine => actor.id,
            Target::Managed(id) if actor.role == Role::SuperAdmin => id,
            Target::Managed(_) => return Err(Failure::Denied),
        };
        if !legacy && (input.version.is_none() || input.is_staff.is_some()) {
            return Err(Failure::Invalid);
        }
        let mut next = self.user_details(id).await?;
        if actor.id != id && (id == 1 || next.user.role == Role::SuperAdmin) {
            return Err(Failure::Denied);
        }
        if input.version.is_some_and(|v| v != next.user.version) {
            return Err(Failure::UserChanged);
        }
        input.apply(&mut next, target, actor.id)?;
        let _guard = self.writes.lock().await;
        let current = self.current(headers).await?;
        if current.id != actor.id || current.session_version != actor.session_version {
            return Err(Failure::Unauthorized);
        }
        // Pin even unversioned legacy writes to the snapshot used for merging.
        let before = self.user_details(id).await?;
        if before.user.version != next.user.version {
            return Err(Failure::UserChanged);
        }
        // Even an administrator cannot claim another account's private preview.
        if actor.id != id {
            for (kind, old, new) in [
                (Avatar, &before.avatar, &next.avatar),
                (Cover, &before.cover_image, &next.cover_image),
            ] {
                if old != new && new.as_deref().is_some_and(|path| kind.matches(path)) {
                    return Err(Failure::ImageMissing(kind));
                }
            }
        }
        if before == next {
            return Ok(before);
        }
        let saved = self.db.save_profile(&next).await?.map_err(|e| match e {
            ProfileConflict::Avatar => Failure::ImageMissing(Avatar),
            ProfileConflict::Cover => Failure::ImageMissing(Cover),
            ProfileConflict::Stale => Failure::UserChanged,
            ProfileConflict::Username => Failure::UserTaken,
            ProfileConflict::Email => Failure::EmailTaken,
        })?;
        if saved.user.session_version != before.user.session_version {
            self.sessions.revoke_user(id);
        }
        Ok(saved)
    }
}

pub(super) fn project(p: &UserProfile) -> serde_json::Value {
    let mut data = profile(&p.user);
    data["bio"] = json!(p.bio);
    data["website"] = json!(p.website);
    data["github"] = json!(p.github);
    data["qq"] = json!(p.qq);
    data["avatar"] = json!(p.avatar);
    data["cover_image"] = json!(p.cover_image);
    data["avatar_source"] = json!(p.avatar_source);
    data["title_id"] = json!(p.title_id);
    data
}

fn response(uri: &Uri, p: &UserProfile) -> Response {
    if uri.path().starts_with("/api/v1/") {
        ok(project(p)).into_response()
    } else {
        Json(project(p)).into_response()
    }
}

pub(super) async fn me(State(s): State<App>, headers: HeaderMap, uri: Uri) -> Result<Response> {
    let actor = s.current(&headers).await?;
    Ok(response(&uri, &s.user_details(actor.id).await?))
}
pub(super) async fn detail(
    State(s): State<App>,
    actor: Staff,
    Path(id): Path<i64>,
    uri: Uri,
) -> Result<Response> {
    actor.require_super()?;
    Ok(response(&uri, &s.user_details(id).await?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AvatarChange {
    #[serde(default, deserialize_with = "present")]
    version: Option<i64>,
    #[serde(deserialize_with = "clearable")]
    avatar: Option<String>,
}

pub(super) async fn update_avatar(
    State(s): State<App>,
    headers: HeaderMap,
    uri: Uri,
    Json(input): Json<AvatarChange>,
) -> Result<Response> {
    let raw = input.avatar.ok_or(Failure::Invalid)?;
    let source = if raw.trim().is_empty() {
        Some("auto")
    } else if rosetta_database::is_local_avatar(raw.trim()) {
        Some("custom")
    } else {
        None
    };
    let changes = Changes {
        version: input.version,
        avatar: Some(raw),
        avatar_source: source.map(str::to_owned),
        ..Default::default()
    };
    let p = s
        .save_details(
            &headers,
            Target::Mine,
            &changes,
            uri.path() == "/api/users/me/avatar",
        )
        .await?;
    Ok(response(&uri, &p))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CoverChange {
    #[serde(default, deserialize_with = "present")]
    version: Option<i64>,
    #[serde(deserialize_with = "clearable")]
    cover_image: Option<String>,
}

pub(super) async fn update_cover(
    State(s): State<App>,
    headers: HeaderMap,
    uri: Uri,
    Json(input): Json<CoverChange>,
) -> Result<Response> {
    let changes = Changes {
        version: input.version,
        cover_image: Some(input.cover_image.ok_or(Failure::Invalid)?),
        ..Default::default()
    };
    let p = s
        .save_details(
            &headers,
            Target::Mine,
            &changes,
            uri.path() == "/api/users/me/cover",
        )
        .await?;
    Ok(response(&uri, &p))
}

pub(super) async fn update_me(
    State(s): State<App>,
    headers: HeaderMap,
    uri: Uri,
    Json(input): Json<Changes>,
) -> Result<Response> {
    let p = s
        .save_details(
            &headers,
            Target::Mine,
            &input,
            uri.path() == "/api/users/me",
        )
        .await?;
    Ok(response(&uri, &p))
}
pub(super) async fn update(
    State(s): State<App>,
    actor: Staff,
    headers: HeaderMap,
    Path(id): Path<i64>,
    uri: Uri,
    Json(input): Json<Changes>,
) -> Result<Response> {
    actor.require_super()?;
    let p = s
        .save_details(
            &headers,
            Target::Managed(id),
            &input,
            uri.path().starts_with("/api/admin/"),
        )
        .await?;
    Ok(response(&uri, &p))
}

#[derive(Deserialize)]
pub(super) struct Saved {
    saved: Option<i64>,
    preferences: Option<i64>,
}

pub(super) async fn settings(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Extension(user): Extension<User>,
    Query(notice): Query<Saved>,
) -> Result<Response> {
    let p = s.user_details(user.id).await?;
    let prefs = s.db.preferences(user.id).await?;
    Ok(Html(s.page(l).settings(
        &p,
        &prefs,
        &s.db.saved_images(user.id).await?,
        if notice.saved == Some(p.user.version) {
            Some(SettingsNotice::Saved)
        } else if notice.preferences == Some(prefs.version) {
            Some(SettingsNotice::PrivacySaved)
        } else {
            None
        },
    ))
    .into_response())
}

type ProfileForm = std::result::Result<Form<Changes>, FormRejection>;

fn form(input: ProfileForm) -> Result<Changes> {
    let Form(changes) = input.map_err(|_| Failure::Invalid)?;
    if changes.role.is_some()
        || changes.is_active.is_some()
        || changes.is_banned.is_some()
        || changes.is_staff.is_some()
    {
        return Err(Failure::Invalid);
    }
    Ok(changes)
}

pub(super) async fn save_settings(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    headers: HeaderMap,
    input: ProfileForm,
) -> Result<Response> {
    let input = form(input);
    let result = match &input {
        Ok(input) => s.save_details(&headers, Target::Mine, input, false).await,
        Err(e) => Err(*e),
    };
    match result {
        Ok(p) => Ok(redirect(
            l,
            &format!("/account/settings?saved={}", p.user.version),
        )),
        Err(Failure::Unauthorized) => Ok(redirect(l, "/login")),
        Err(e) => {
            let current = s.current(&headers).await?;
            let mut p = s.user_details(current.id).await?;
            if let Ok(changes) = input {
                changes.refill(&mut p);
            }
            Ok((
                e.details().0,
                Html(s.page(l).settings(
                    &p,
                    &s.db.preferences(current.id).await?,
                    &s.db.saved_images(current.id).await?,
                    Some(SettingsNotice::Error(e.message(l))),
                )),
            )
                .into_response())
        }
    }
}

pub(super) async fn save_admin(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    input: ProfileForm,
) -> Result<Response> {
    actor.require_super()?;
    let mut input = form(input);
    let result = match &mut input {
        Ok(input) => {
            // Upgraded accounts start without email. The blank control is optional
            // only while the account still has no address.
            if input.email.as_deref() == Some("")
                && s.db.user(id).await?.is_some_and(|u| u.email.is_none())
            {
                input.email = None;
            }
            s.save_details(&headers, Target::Managed(id), input, false)
                .await
        }
        Err(e) => Err(*e),
    };
    match result {
        Ok(p) => Ok(redirect(
            l,
            &format!("/admin/users/{id}/edit?saved={}", p.user.version),
        )),
        Err(Failure::Unauthorized) => Ok(redirect(l, "/login")),
        Err(e) => {
            edit_page(
                &s,
                l,
                actor,
                id,
                EditFeedback::ProfileError(e, input.as_ref().ok()),
            )
            .await
        }
    }
}
