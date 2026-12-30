//! Shared identity and authorization for raw HTTP clients and native forms.
use super::*;
use axum::{
    extract::FromRequestParts,
    http::{Uri, request::Parts},
};
use rosetta_auth::{hash_password, verify_password};
use tokio::sync::MutexGuard;

mod account;
pub(super) use account::AccountIssue;
mod authors;
mod images;
use rosetta_web::SettingsNotice;
mod directory;
mod password_reset;
pub(super) use password_reset::ResetCodes;
pub use password_reset::ResetDelivery;
mod preferences;
mod profiles;
mod register;
pub(super) use profiles::{email, link};
mod reset;
mod titles;

pub(super) fn api() -> Router<App> {
    authors::api()
        .merge(titles::api())
        .merge(images::api())
        .route("/api/users/", get(directory::roster))
        .route("/api/v1/users/", get(directory::roster))
        .route(
            "/api/v1/users/me/preferences",
            get(preferences::me).put(preferences::save),
        )
        .route(
            "/api/users/me/preferences",
            get(preferences::me).put(preferences::save),
        )
        .route(
            "/api/v1/users/me",
            get(profiles::me)
                .put(profiles::update_me)
                .delete(account::deactivate),
        )
        .route(
            "/api/users/me",
            get(profiles::me)
                .put(profiles::update_me)
                .delete(account::deactivate),
        )
        .route("/api/users/refresh", post(account::refresh))
        .route("/api/users/register", post(register::submit))
        .route("/api/v1/auth/register", post(register::submit))
        .route("/api/v1/auth/refresh", post(account::refresh))
        .route(
            "/api/users/password-reset-request",
            post(password_reset::request),
        )
        .route(
            "/api/v1/auth/password-reset-request",
            post(password_reset::request),
        )
        .route("/api/users/password-reset", post(password_reset::confirm))
        .route("/api/v1/auth/password-reset", post(password_reset::confirm))
        .route("/api/users/me/change-password", post(legacy_password))
        .route("/api/users/me/password", post(password))
        .route("/api/v1/users/me/password", post(password))
        .route("/api/v1/admin/users", get(directory::list).post(create))
        .route("/api/admin/users", get(directory::legacy))
        .route(
            "/api/v1/admin/users/{id}/reset-password",
            post(reset::submit),
        )
        .route("/api/admin/users/{id}/reset-password", post(reset::legacy))
        .route(
            "/api/v1/admin/users/{id}",
            get(profiles::detail).put(profiles::update).patch(update),
        )
        .route(
            "/api/admin/users/{id}",
            get(profiles::detail).put(profiles::update),
        )
        .route_layer(middleware::from_fn(localized_errors))
}

pub(super) fn language(headers: &HeaderMap) -> Lang {
    let value = headers
        .get(header::ACCEPT_LANGUAGE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    match value
        .split([',', ';'])
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "en" | "en-us" | "en-gb" => Lang::En,
        "ja" | "ja-jp" => Lang::Ja,
        "zh_hant" | "zh-hant" | "zh-tw" | "zh-hk" => Lang::Hant,
        _ => Lang::Zh,
    }
}

async fn localized_errors(req: Request, next: Next) -> Response {
    let lang = language(req.headers());
    let reply = next.run(req).await;
    if let Some(error) = reply.extensions().get::<Failure>() {
        return error.response_in(lang);
    }
    if reply.status().is_client_error() {
        // Keep extractor statuses while suppressing its input-dependent text.
        let mut normalized = Failure::Invalid.response_in(lang);
        *normalized.status_mut() = reply.status();
        return normalized;
    }
    reply
}

pub(super) fn routes(l: Lang) -> Router<App> {
    authors::routes(l)
        .merge(titles::routes(l))
        .merge(images::routes(l))
        .route(
            &l.path("/register"),
            get(register::page).post(register::form),
        )
        .route(
            &l.path("/forgot-password"),
            get(password_reset::page).post(password_reset::request_form),
        )
        .route(
            &l.path("/forgot-password/confirm"),
            post(password_reset::confirm_form),
        )
        .route(&l.path("/account/preferences"), post(preferences::form))
        .route(&l.path("/account"), get(account).post(password_form))
        .route(
            &l.path("/account/settings"),
            get(profiles::settings).post(profiles::save_settings),
        )
        .route(
            &l.path("/admin/users/{id}/profile"),
            post(profiles::save_admin),
        )
        .route(
            &l.path("/admin/users"),
            get(directory::index).post(create_form),
        )
        .route(
            &l.path("/admin/users/{id}/reset-password"),
            post(reset::form),
        )
        .route(
            &l.path("/admin/users/{id}/edit"),
            get(edit).post(update_form),
        )
}

#[derive(Clone, Copy)]
pub(super) struct Staff {
    pub id: i64,
    version: i64,
    superuser: bool,
}

impl Staff {
    pub fn scope(self) -> Option<i64> {
        (!self.superuser).then_some(self.id)
    }

    fn require_super(self) -> Result<()> {
        self.superuser.then_some(()).ok_or(Failure::Denied)
    }
}

impl FromRequestParts<App> for Staff {
    type Rejection = Failure;
    async fn from_request_parts(parts: &mut Parts, s: &App) -> Result<Self> {
        let loaded;
        let user = if let Some(user) = parts.extensions.get::<User>() {
            user
        } else {
            loaded = s.current(&parts.headers).await?;
            &loaded
        };
        if !user.role.staff() {
            return Err(Failure::Denied);
        }
        Ok(Self {
            id: user.id,
            version: user.session_version,
            superuser: user.role == Role::SuperAdmin,
        })
    }
}

impl Service {
    pub(super) async fn current(&self, headers: &HeaderMap) -> Result<User> {
        let identity = self
            .sessions
            .identity(accounts::session(headers))
            .ok_or(Failure::Unauthorized)?;
        self.db
            .user(identity.id)
            .await?
            .filter(|user| user.enabled() && user.session_version == identity.version)
            .ok_or(Failure::Unauthorized)
    }

    pub(super) async fn active_staff_lock(
        &self,
        actor: Staff,
        headers: &HeaderMap,
    ) -> Result<MutexGuard<'_, ()>> {
        let guard = self.staff_lock(actor, None).await?;
        // Logout revokes the individual session without changing the database version.
        let identity = rosetta_auth::Identity {
            id: actor.id,
            version: actor.version,
        };
        if self.sessions.identity(accounts::session(headers)) != Some(identity) {
            return Err(Failure::Unauthorized);
        }
        Ok(guard)
    }

    // Authentication may precede body extraction. Check revocation again AFTER
    // entering the same critical section as access changes and slug reuse.
    pub(super) async fn staff_lock(
        &self,
        actor: Staff,
        slug: Option<&str>,
    ) -> Result<MutexGuard<'_, ()>> {
        let guard = self.writes.lock().await;
        let user = self.db.user(actor.id).await?.ok_or(Failure::Unauthorized)?;
        if !user.enabled()
            || user.session_version != actor.version
            || !user.role.staff()
            || actor.superuser != (user.role == Role::SuperAdmin)
        {
            return Err(Failure::Unauthorized);
        }
        if let (Some(id), Some(slug)) = (actor.scope(), slug)
            && self
                .db
                .article_author(slug)
                .await?
                .is_some_and(|owner| owner != id)
        {
            return Err(Failure::Denied);
        }
        Ok(guard)
    }

    async fn add_user(&self, actor: Staff, input: NewUser) -> Result<User> {
        actor.require_super()?;
        if !accounts::valid_text(&input.username, 64) || input.username.contains(['<', '>']) {
            return Err(Failure::Invalid);
        }
        let role = role(input.role.as_deref().unwrap_or("subscriber"))?;
        validate_password(&input.password)?;
        let hash = hash_password(input.password).await?;
        let _guard = self.staff_lock(actor, None).await?;
        self.db
            .create_user(
                input.username.trim(),
                &hash,
                role,
                input.is_active.unwrap_or(true),
            )
            .await?
            .ok_or(Failure::UserTaken)
    }

    async fn set_access(&self, actor: Staff, id: i64, input: Access) -> Result<User> {
        actor.require_super()?;
        if id == actor.id {
            return Err(Failure::SelfChange);
        }
        let _guard = self.staff_lock(actor, None).await?;
        let mut user = self.db.user(id).await?.ok_or(Failure::Missing)?;
        if user.role == Role::SuperAdmin {
            return Err(Failure::Denied);
        }
        if input.version != user.version {
            return Err(Failure::UserChanged);
        }
        if input.role.is_none() && input.is_active.is_none() && input.is_banned.is_none() {
            return Err(Failure::Invalid);
        }
        let new_role = input
            .role
            .as_deref()
            .map(role)
            .transpose()?
            .unwrap_or(user.role);
        let active = input.is_active.unwrap_or(user.is_active);
        let banned = input.is_banned.unwrap_or(user.is_banned);
        if (new_role, active, banned) == (user.role, user.is_active, user.is_banned) {
            return Ok(user);
        }
        user.role = new_role;
        user.is_active = active;
        user.is_banned = banned;
        let changed = self
            .db
            .change_access(&user)
            .await?
            .ok_or(Failure::UserChanged)?;
        self.sessions.revoke_user(id);
        Ok(changed)
    }

    async fn replace_password(&self, headers: &HeaderMap, input: Password) -> Result<()> {
        let user = self.current(headers).await?;
        validate_password(&input.new_password)?;
        if input.old_password == input.new_password {
            return Err(Failure::SamePassword);
        }
        if input.old_password.chars().count() > 256 {
            return Err(Failure::WrongPassword);
        }
        self.limit_verification(&user.username).await?;
        let (id, version, hash) = self
            .db
            .credentials(&user.username)
            .await?
            .ok_or(Failure::UserChanged)?;
        if (id, version) != (user.id, user.version) {
            return Err(Failure::UserChanged);
        }
        if !verify_password(hash, input.old_password).await {
            return Err(Failure::WrongPassword);
        }
        let next = hash_password(input.new_password).await?;
        let _guard = self.writes.lock().await;
        let current = self.current(headers).await?;
        if user.version != current.version || !self.db.change_password(&user, &next).await? {
            return Err(Failure::UserChanged);
        }
        self.sessions.revoke_user(user.id);
        Ok(())
    }
}

fn role(value: &str) -> Result<Role> {
    if value == "super_admin" {
        return Err(Failure::Denied);
    }
    Role::ASSIGNABLE
        .into_iter()
        .find(|r| r.key() == value)
        .ok_or(Failure::InvalidRole)
}

fn validate_password(value: &str) -> Result<()> {
    if !(12..=256).contains(&value.chars().count()) || value.trim().is_empty() {
        return Err(Failure::Weak);
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewUser {
    username: String,
    password: String,
    role: Option<String>,
    is_active: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Access {
    version: i64,
    role: Option<String>,
    is_active: Option<bool>,
    is_banned: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Password {
    old_password: String,
    new_password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyPassword {
    current_password: String,
    new_password: String,
}

fn profile(user: &User) -> serde_json::Value {
    json!({"id":user.id,"username":user.username,"version":user.version,"role":user.role,
           "nickname":user.nickname,"email":user.email,
           "is_staff":user.role.staff(),"is_superuser":user.role==Role::SuperAdmin,
           "is_active":user.is_active,"is_banned":user.is_banned})
}

async fn legacy_password(
    State(s): State<App>,
    headers: HeaderMap,
    Json(input): Json<LegacyPassword>,
) -> Result<Response> {
    if input.current_password.is_empty() {
        return Err(Failure::Invalid);
    }
    let password = Password {
        old_password: input.current_password,
        new_password: input.new_password,
    };
    s.replace_password(&headers, password).await?;
    let message = language(&headers).text(
        "密码修改成功",
        "Password changed.",
        "パスワードを変更しました。",
        "密碼修改成功",
    );
    password_message(&s, message)
}

fn password_message(s: &Service, message: &str) -> Result<Response> {
    let reply = Json(json!({"success":true,"message":message})).into_response();
    accounts::cookie(s, reply, "")
}

async fn password(
    State(s): State<App>,
    uri: Uri,
    headers: HeaderMap,
    Json(input): Json<Password>,
) -> Result<Response> {
    s.replace_password(&headers, input).await?;
    if uri.path() == "/api/users/me/password" {
        let message = language(&headers).text(
            "密码修改成功，所有设备已下线",
            "Password changed. All devices have been signed out.",
            "パスワードを変更し、すべての端末からログアウトしました。",
            "密碼修改成功，所有裝置已登出",
        );
        return password_message(&s, message);
    }
    accounts::cookie(&s, ok(json!({"authenticated":false})).into_response(), "")
}
async fn create(
    State(s): State<App>,
    actor: Staff,
    Json(input): Json<NewUser>,
) -> Result<Response> {
    let user = s.add_user(actor, input).await?;
    Ok((
        Status::CREATED,
        ok(profiles::project(&s.user_details(user.id).await?)),
    )
        .into_response())
}
async fn update(
    State(s): State<App>,
    actor: Staff,
    Path(id): Path<i64>,
    Json(input): Json<Access>,
) -> Result<Response> {
    Ok(ok(profile(&s.set_access(actor, id, input).await?)).into_response())
}
async fn account(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Extension(user): Extension<User>,
) -> Result<Html<String>> {
    let images = s.db.saved_images(user.id).await?;
    Ok(Html(s.page(l).profile(
        &user,
        images.cover.as_deref(),
        &comments::totals(&s, &user).await?,
        None,
    )))
}
async fn password_form(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Extension(user): Extension<User>,
    headers: HeaderMap,
    Form(input): Form<Password>,
) -> Result<Response> {
    match s.replace_password(&headers, input).await {
        Ok(()) => accounts::cookie(&s, redirect(l, "/login"), ""),
        Err(e) => Ok((
            e.details().0,
            Html(s.page(l).profile(
                &user,
                s.db.saved_images(user.id).await?.cover.as_deref(),
                &comments::totals(&s, &user).await?,
                Some(e.message(l)),
            )),
        )
            .into_response()),
    }
}

async fn create_form(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Form(input): Form<NewUser>,
) -> Result<Response> {
    match s.add_user(actor, input).await {
        Ok(_) => Ok(redirect(l, "/admin/users")),
        Err(e) => directory::render(&s, l, actor, directory::Browse::default(), Some(e)).await,
    }
}

enum EditFeedback<'a> {
    View(EditNotice),
    ProfileError(Failure, Option<&'a profiles::Changes>),
    AccessError(Failure),
    ResetError(Failure),
}

async fn edit_page(
    s: &Service,
    l: Lang,
    actor: Staff,
    id: i64,
    feedback: EditFeedback<'_>,
) -> Result<Response> {
    actor.require_super()?;
    let own = id == actor.id;
    if own && let EditFeedback::AccessError(e) | EditFeedback::ResetError(e) = feedback {
        return Ok((e.details().0, Html(s.page(l).access_notice(e.message(l)))).into_response());
    }
    let Some(mut target) = s.db.user_profile(id).await? else {
        return Ok(public::not_found(s, l));
    };
    if !own && (target.user.role == Role::SuperAdmin || id == 1) {
        return Err(Failure::Denied);
    }
    let v = target.user.version;
    let (error, reset, saved) = match feedback {
        EditFeedback::View(notice) => (
            None,
            !own && v > 1 && notice.reset == Some(v),
            notice.saved == Some(v),
        ),
        EditFeedback::AccessError(e) => (Some(e), false, false),
        EditFeedback::ProfileError(e, changes) => {
            if let Some(changes) = changes {
                changes.refill(&mut target);
            }
            (Some(e), false, false)
        }
        EditFeedback::ResetError(e) => (Some(e), true, false),
    };
    let status = error.map_or(Status::OK, |e| e.details().0);
    Ok((
        status,
        Html(
            s.page(l)
                .edit_user(&target, own, error.map(|e| e.message(l)), reset, saved),
        ),
    )
        .into_response())
}
#[derive(Deserialize)]
struct EditNotice {
    reset: Option<i64>,
    saved: Option<i64>,
}
async fn edit(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Path(id): Path<i64>,
    Query(notice): Query<EditNotice>,
) -> Result<Response> {
    edit_page(&s, l, actor, id, EditFeedback::View(notice)).await
}
async fn update_form(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    Path(id): Path<i64>,
    Form(input): Form<Access>,
) -> Result<Response> {
    match s.set_access(actor, id, input).await {
        Ok(_) => Ok(redirect(l, "/admin/users")),
        Err(e) => edit_page(&s, l, actor, id, EditFeedback::AccessError(e)).await,
    }
}
