use super::*;
use axum::extract::rejection::FormRejection;
use rosetta_database::ProfileConflict;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Signup {
    username: String,
    email: String,
    password: String,
    nickname: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SignupForm {
    #[serde(default)]
    username: String,
    email: String,
    nickname: String,
    password: String,
    confirm_password: String,
    consent: Option<String>,
}

impl Service {
    async fn registration_open(&self) -> Result<()> {
        let data = self.seo_config.read(&self.db).await?;
        if settings::Group::Features.view(&data.site)["enable_registration"] != true {
            return Err(Failure::Account(AccountIssue::Closed));
        }
        Ok(())
    }

    async fn check_available(&self, name: &str, address: &str, race: bool) -> Result<()> {
        if let Some(conflict) = self.db.registration_conflict(name, address).await? {
            return Err(Failure::Account(AccountIssue::Taken {
                email: conflict == ProfileConflict::Email,
                race,
            }));
        }
        Ok(())
    }

    async fn register(
        &self,
        headers: &HeaderMap,
        peer: account::Peer,
        input: Signup,
    ) -> Result<String> {
        self.registration_open().await?;
        account::limit(self, peer, "register").await?;
        let name = input.username.trim();
        if !(3..=64).contains(&name.len())
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(Failure::Invalid);
        }
        let address = email(&input.email)?;
        let fallback: String = name.chars().take(50).collect();
        let nickname = input
            .nickname
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .unwrap_or(&fallback);
        if !accounts::valid_text(nickname, 50) || nickname.contains(['<', '>']) {
            return Err(Failure::Invalid);
        }
        account::strong(&input.password)?;
        self.check_available(name, &address, false).await?;
        let hash = hash_password(input.password).await?;
        let _guard = self.writes.lock().await;
        self.registration_open().await?;
        let Some(user) = self
            .db
            .register_subscriber(name, &address, nickname, &hash)
            .await?
        else {
            self.check_available(name, &address, true).await?;
            return Err(Failure::UserChanged);
        };
        self.sessions.revoke(accounts::session(headers));
        self.changed();
        tracing::info!(user_id = user.id, "account.registered");
        Ok(self.sessions.create(rosetta_auth::Identity {
            id: user.id,
            version: user.session_version,
        }))
    }
}

pub(super) async fn submit(
    State(s): State<App>,
    headers: HeaderMap,
    peer: account::Peer,
    Json(input): Json<Signup>,
) -> Result<Response> {
    let id = s.register(&headers, peer, input).await?;
    let reply = (
        Status::CREATED,
        ok(json!({"authenticated":true,"expires_in":43200})),
    )
        .into_response();
    accounts::cookie(&s, reply, &id)
}

fn show(s: &Service, l: Lang, issue: Option<Failure>) -> Response {
    let open = !matches!(issue, Some(Failure::Account(AccountIssue::Closed)));
    let status = issue.map_or(Status::OK, |e| e.details().0);
    (
        status,
        Html(s.page(l).registration(open, issue.map(|e| e.message(l)))),
    )
        .into_response()
}

pub(super) async fn page(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    headers: HeaderMap,
) -> Response {
    if s.current(&headers).await.is_ok() {
        return redirect(l, "/account");
    }
    show(&s, l, s.registration_open().await.err())
}

fn derive(value: &str) -> String {
    value
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(50)
        .collect()
}

impl SignupForm {
    fn validate(self) -> Result<Signup> {
        if self.password != self.confirm_password {
            return Err(Failure::PasswordMismatch);
        }
        if self.consent.as_deref() != Some("yes") {
            return Err(Failure::Account(AccountIssue::Consent));
        }
        if self.nickname.trim().is_empty() {
            return Err(Failure::Invalid);
        }
        let mut username = self.username;
        if username.trim().is_empty() {
            username = derive(self.email.split('@').next().unwrap_or_default());
            if username.len() < 3 {
                username = derive(&self.nickname);
            }
        }
        Ok(Signup {
            username,
            email: self.email,
            password: self.password,
            nickname: Some(self.nickname),
        })
    }
}

pub(super) async fn form(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    headers: HeaderMap,
    peer: account::Peer,
    input: std::result::Result<Form<SignupForm>, FormRejection>,
) -> Result<Response> {
    let result = match input
        .map_err(|_| Failure::Invalid)
        .and_then(|Form(f)| f.validate())
    {
        Ok(data) => s.register(&headers, peer, data).await,
        Err(e) => Err(e),
    };
    match result {
        Ok(id) => accounts::cookie(&s, redirect(l, "/account"), &id),
        Err(e) => Ok(show(&s, l, Some(e))),
    }
}
