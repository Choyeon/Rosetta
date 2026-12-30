use super::*;
use rosetta_auth::{hash_password, verify_password};
use rosetta_web::Credentials;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Setup {
    site_name: String,
    username: String,
    password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Login {
    username: String,
    password: String,
}

pub(super) fn session(headers: &HeaderMap) -> &str {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(';'))
        .find_map(|pair| pair.trim().strip_prefix("rosetta_session="))
        .unwrap_or_default()
}

pub(super) fn cookie(s: &Service, mut response: Response, id: &str) -> Result<Response> {
    let tls = if s.base.starts_with("https://") {
        "; Secure"
    } else {
        ""
    };
    let age = if id.is_empty() { 0 } else { 43200 };
    let value = format!("rosetta_session={id}; Path=/; HttpOnly; SameSite=Lax; Max-Age={age}{tls}");
    response.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_str(&value).map_err(|_| Failure::Internal)?,
    );
    Ok(response)
}

pub(super) fn valid_text(text: &str, max: usize) -> bool {
    !text.trim().is_empty() && text.chars().count() <= max && !text.chars().any(char::is_control)
}

impl Service {
    async fn install(&self, form: &mut Setup) -> Result<()> {
        let _guard = self.writes.lock().await;
        if self.site.get().is_some() {
            return Err(Failure::Installed);
        }
        if !valid_text(&form.site_name, 80)
            || !valid_text(&form.username, 64)
            || !(12..=256).contains(&form.password.chars().count())
            || form.password.trim().is_empty()
        {
            return Err(Failure::Invalid);
        }
        let hash = hash_password(std::mem::take(&mut form.password)).await?;
        let name = form.site_name.trim();
        self.db.install(name, form.username.trim(), &hash).await?;
        let _ = self.site.set(name.to_owned());
        Ok(())
    }

    // A single busy account should not exhaust the entire site's minute budget.
    pub(super) async fn limit_verification(&self, username: &str) -> Result<()> {
        let mut attempts = self.attempts.lock().await;
        attempts.retain(|(stamp, _)| stamp.elapsed() < Duration::from_secs(60));
        if attempts.len() >= 120
            || attempts.iter().filter(|(_, name)| name == username).count() >= 12
        {
            return Err(Failure::Busy);
        }
        attempts.push_back((Instant::now(), username.to_owned()));
        Ok(())
    }

    async fn authenticate(&self, form: &mut Login, headers: &HeaderMap) -> Result<(String, User)> {
        if !valid_text(&form.username, 64)
            || form.password.is_empty()
            || form.password.chars().count() > 256
        {
            return Err(Failure::Credentials);
        }
        self.limit_verification(form.username.trim()).await?;
        let (id, version, hash) = self
            .db
            .credentials(form.username.trim())
            .await?
            .ok_or(Failure::Credentials)?;
        if !verify_password(hash, std::mem::take(&mut form.password)).await {
            return Err(Failure::Credentials);
        }
        let _guard = self.writes.lock().await;
        let user = self
            .db
            .user(id)
            .await?
            .filter(|u| u.version == version)
            .ok_or(Failure::Credentials)?;
        if !user.enabled() {
            return Err(Failure::Disabled);
        }
        self.sessions.revoke(session(headers));
        Ok((
            self.sessions.create(rosetta_auth::Identity {
                id,
                version: user.session_version,
            }),
            user,
        ))
    }
}

pub(super) async fn status(State(s): State<App>) -> impl IntoResponse {
    ok(json!({"installed":s.site.get().is_some(),"database":s.db.engine()}))
}

pub(super) async fn install(State(s): State<App>, Json(mut form): Json<Setup>) -> Result<Response> {
    s.install(&mut form).await?;
    Ok((Status::CREATED, ok(json!({"installed":true}))).into_response())
}

pub(super) async fn sign_in(
    State(s): State<App>,
    headers: HeaderMap,
    Json(mut form): Json<Login>,
) -> Result<Response> {
    let (id, _) = s.authenticate(&mut form, &headers).await?;
    cookie(&s, ok(json!({"authenticated":true})).into_response(), &id)
}

pub(super) async fn sign_out(State(s): State<App>, headers: HeaderMap) -> Result<Response> {
    let _guard = s.writes.lock().await;
    s.sessions.revoke(session(&headers));
    cookie(&s, ok(json!({"authenticated":false})).into_response(), "")
}

pub(super) async fn setup(State(s): State<App>, Extension(l): Extension<Lang>) -> Response {
    if s.site.get().is_some() {
        return redirect(l, "/login");
    }
    Html(
        s.page(l)
            .account(true, s.db.engine(), Credentials::default()),
    )
    .into_response()
}

fn landing(user: &User) -> &'static str {
    if user.role.staff() {
        "/admin"
    } else {
        "/account"
    }
}

pub(super) async fn login(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    headers: HeaderMap,
) -> Response {
    if let Ok(user) = s.current(&headers).await {
        return redirect(l, landing(&user));
    }
    Html(
        s.page(l)
            .account(false, s.db.engine(), Credentials::default()),
    )
    .into_response()
}

pub(super) async fn install_form(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    Form(mut form): Form<Setup>,
) -> Response {
    match s.install(&mut form).await {
        Ok(()) | Err(Failure::Installed) => redirect(l, "/login"),
        Err(e) => (
            e.details().0,
            Html(s.page(l).account(
                true,
                s.db.engine(),
                Credentials {
                    site_name: &form.site_name,
                    username: &form.username,
                    error: Some(e.message(l)),
                },
            )),
        )
            .into_response(),
    }
}

pub(super) async fn login_form(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    headers: HeaderMap,
    Form(mut form): Form<Login>,
) -> Result<Response> {
    match s.authenticate(&mut form, &headers).await {
        Ok((id, user)) => cookie(&s, redirect(l, landing(&user)), &id),
        Err(e) => Ok((
            e.details().0,
            Html(s.page(l).account(
                false,
                s.db.engine(),
                Credentials {
                    username: &form.username,
                    error: Some(e.message(l)),
                    ..Default::default()
                },
            )),
        )
            .into_response()),
    }
}

pub(super) async fn logout_form(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    headers: HeaderMap,
) -> Result<Response> {
    let _guard = s.writes.lock().await;
    s.sessions.revoke(session(&headers));
    cookie(&s, redirect(l, "/login"), "")
}
