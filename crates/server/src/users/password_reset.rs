//! Local, bounded reset challenges. Delivery is opt-in and never an HTTP debug echo.
use super::*;
use axum::extract::rejection::FormRejection;
use sha2::{Digest, Sha256};
use std::{collections::HashMap, pin::Pin};

const TTL: Duration = Duration::from_secs(15 * 60);
const INVALID: Failure = Failure::Account(AccountIssue::ResetInvalid);
type Receipt = Pin<Box<dyn Future<Output = bool> + Send>>;

/// Trusted in-process adapter supplied as an Axum Extension. Only a positive
/// delivery receipt activates a code. The default router has no transport.
#[derive(Clone)]
pub struct ResetDelivery(Arc<dyn Fn(String, String) -> Receipt + Send + Sync>);

impl ResetDelivery {
    pub fn new<F, Fut>(send: F) -> Self
    where
        F: Fn(String, String) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = bool> + Send + 'static,
    {
        Self(Arc::new(move |address, code| Box::pin(send(address, code))))
    }
}

struct Challenge {
    version: i64,
    nonce: u128,
    expires: Instant,
    digest: [u8; 32],
    attempts: u8,
    active: bool,
}

fn digest(nonce: u128, code: &str) -> [u8; 32] {
    Sha256::new()
        .chain_update(nonce.to_le_bytes())
        .chain_update(code.as_bytes())
        .finalize()
        .into()
}

#[derive(Default)]
pub(crate) struct ResetCodes(HashMap<i64, Challenge>);

impl ResetCodes {
    fn begin(&mut self, user: &User, now: Instant) -> Option<(u128, String)> {
        self.0.retain(|_, c| c.expires > now);
        let previous = self.0.remove(&user.id);
        if self.0.len() >= 4096 {
            return None;
        }
        let nonce = rand::random();
        let mut code;
        loop {
            code = format!("{:06}", rand::random_range(0..1_000_000u32));
            if !previous
                .as_ref()
                .is_some_and(|c| c.digest == digest(c.nonce, &code))
            {
                break;
            }
        }
        self.0.insert(
            user.id,
            Challenge {
                version: user.version,
                nonce,
                expires: now + TTL,
                digest: digest(nonce, &code),
                attempts: 0,
                active: false,
            },
        );
        Some((nonce, code))
    }

    fn delivered(&mut self, id: i64, nonce: u128, success: bool) {
        if let Some(c) = self.0.get_mut(&id).filter(|c| c.nonce == nonce) {
            if success {
                c.active = true;
            } else {
                self.0.remove(&id);
            }
        }
    }

    fn claim(&mut self, user: &User, input: &Confirmation, now: Instant) -> Result<u128> {
        let c = self
            .0
            .get_mut(&user.id)
            .filter(|c| c.active && c.expires > now && c.version == user.version)
            .ok_or(INVALID)?;
        if c.digest != digest(c.nonce, &input.code) {
            c.attempts += 1;
            if c.attempts >= 5 {
                self.0.remove(&user.id);
            }
            return Err(INVALID);
        }
        account::strong(&input.new_password)?;
        // Claim once before Argon2. A resend during hashing replaces the nonce.
        c.active = false;
        Ok(c.nonce)
    }

    fn consume(&mut self, id: i64, nonce: u128, now: Instant) -> Result<()> {
        if !self
            .0
            .get(&id)
            .is_some_and(|c| c.nonce == nonce && c.expires > now)
        {
            return Err(INVALID);
        }
        self.0.remove(&id);
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RequestCode {
    email_or_username: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Confirmation {
    token_or_email: String,
    code: String,
    new_password: String,
}

type Delivery = Option<Extension<ResetDelivery>>;

impl Service {
    async fn recovery_user(&self, account: &str) -> Result<Option<User>> {
        if !accounts::valid_text(account, 255) {
            return Err(Failure::Invalid);
        }
        Ok(self
            .db
            .recovery_user(account.trim())
            .await?
            .filter(|u| u.enabled()))
    }

    async fn request_code(
        &self,
        peer: account::Peer,
        delivery: Delivery,
        account: &str,
    ) -> Result<()> {
        account::limit(self, peer, "reset-request").await?;
        let Some(user) = self.recovery_user(account).await? else {
            return Ok(());
        };
        let Some(address) = user.email.as_deref().and_then(|v| email(v).ok()) else {
            return Ok(());
        };
        let Some(Extension(sender)) = delivery else {
            self.reset_codes.lock().await.0.remove(&user.id);
            return Ok(());
        };
        let Some((nonce, code)) = self.reset_codes.lock().await.begin(&user, Instant::now()) else {
            return Ok(());
        };
        let delivered = tokio::time::timeout(Duration::from_secs(10), (sender.0)(address, code))
            .await
            .unwrap_or(false);
        self.reset_codes
            .lock()
            .await
            .delivered(user.id, nonce, delivered);
        Ok(())
    }

    async fn confirm_reset(&self, peer: account::Peer, input: Confirmation) -> Result<i64> {
        account::limit(self, peer, "reset-confirm").await?;
        if input.code.len() != 6 || !input.code.bytes().all(|c| c.is_ascii_digit()) {
            return Err(INVALID);
        }
        let user = self
            .recovery_user(&input.token_or_email)
            .await?
            .ok_or(INVALID)?;
        let nonce = self
            .reset_codes
            .lock()
            .await
            .claim(&user, &input, Instant::now())?;
        let (_, _, old) = self
            .db
            .credentials(&user.username)
            .await?
            .filter(|(id, ver, _)| (*id, *ver) == (user.id, user.version))
            .ok_or(INVALID)?;
        if verify_password(old, input.new_password.clone()).await {
            return Err(Failure::Account(AccountIssue::Unchanged));
        }
        let next = hash_password(input.new_password).await?;
        let _guard = self.writes.lock().await;
        self.reset_codes
            .lock()
            .await
            .consume(user.id, nonce, Instant::now())?;
        if !self.db.change_password(&user, &next).await? {
            return Err(INVALID);
        }
        self.sessions.revoke_user(user.id);
        tracing::info!(user_id = user.id, "account.password_reset");
        Ok(user.id)
    }
}

pub(super) async fn request(
    State(s): State<App>,
    headers: HeaderMap,
    peer: account::Peer,
    delivery: Delivery,
    Json(input): Json<RequestCode>,
) -> Result<Response> {
    s.request_code(peer, delivery, &input.email_or_username)
        .await?;
    Ok(
        Json(json!({"success":true,"message":rosetta_web::reset_notice(language(&headers))}))
            .into_response(),
    )
}

fn clear(
    s: &Service,
    caller: Option<rosetta_auth::Identity>,
    id: i64,
    response: Response,
) -> Result<Response> {
    if caller.is_some_and(|who| who.id == id) {
        accounts::cookie(s, response, "")
    } else {
        Ok(response)
    }
}

pub(super) async fn confirm(
    State(s): State<App>,
    headers: HeaderMap,
    peer: account::Peer,
    Json(input): Json<Confirmation>,
) -> Result<Response> {
    let caller = s.sessions.identity(accounts::session(&headers));
    let id = s.confirm_reset(peer, input).await?;
    let response =
        Json(json!({"success":true,"message":rosetta_web::reset_done(language(&headers))}))
            .into_response();
    clear(&s, caller, id, response)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ConfirmForm {
    token_or_email: String,
    code: String,
    new_password: String,
    confirm_password: String,
}

fn show(
    s: &Service,
    l: Lang,
    account: Option<&str>,
    error: Option<Failure>,
    done: bool,
) -> Response {
    let status = error.map_or(Status::OK, |e| e.details().0);
    (
        status,
        Html(
            s.page(l)
                .forgot_password(account, error.map(|e| e.message(l)), done),
        ),
    )
        .into_response()
}

pub(super) async fn page(State(s): State<App>, Extension(l): Extension<Lang>) -> Response {
    show(&s, l, None, None, false)
}

pub(super) async fn request_form(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    peer: account::Peer,
    delivery: Delivery,
    input: std::result::Result<Form<RequestCode>, FormRejection>,
) -> Response {
    let Ok(Form(input)) = input else {
        return show(&s, l, None, Some(Failure::Invalid), false);
    };
    let name = input.email_or_username.trim();
    match s.request_code(peer, delivery, name).await {
        Ok(()) => show(&s, l, Some(name), None, false),
        Err(e) => show(&s, l, None, Some(e), false),
    }
}

pub(super) async fn confirm_form(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    headers: HeaderMap,
    peer: account::Peer,
    input: std::result::Result<Form<ConfirmForm>, FormRejection>,
) -> Result<Response> {
    let Ok(Form(input)) = input else {
        return Ok(show(&s, l, None, Some(Failure::Invalid), false));
    };
    let caller = s.sessions.identity(accounts::session(&headers));
    let name = input.token_or_email.trim();
    let result = if input.new_password != input.confirm_password {
        Err(Failure::PasswordMismatch)
    } else {
        s.confirm_reset(
            peer,
            Confirmation {
                token_or_email: name.to_owned(),
                code: input.code,
                new_password: input.new_password,
            },
        )
        .await
    };
    match result {
        Ok(id) => clear(&s, caller, id, show(&s, l, None, None, true)),
        Err(e) => Ok(show(
            &s,
            l,
            accounts::valid_text(name, 255).then_some(name),
            Some(e),
            false,
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user() -> User {
        User {
            id: 2,
            username: "reader".into(),
            version: 1,
            session_version: 1,
            role: Role::Subscriber,
            is_active: true,
            is_banned: false,
            email: None,
            nickname: None,
        }
    }

    fn input(code: String) -> Confirmation {
        Confirmation {
            token_or_email: "reader".into(),
            code,
            new_password: format!("Ab9{:032x}", rand::random::<u128>()),
        }
    }

    #[test]
    fn expiry_delivery_order_and_resend_during_hash() {
        let mut store = ResetCodes::default();
        let user = user();
        let now = Instant::now();
        let (first, _) = store.begin(&user, now).unwrap();
        let (second, code) = store.begin(&user, now).unwrap();
        let input = input(code);
        store.delivered(user.id, first, true);
        assert!(store.claim(&user, &input, now).is_err());
        store.delivered(user.id, second, true);
        store.delivered(user.id, first, false);
        assert!(store.claim(&user, &input, now + TTL).is_err());
        let ticket = store
            .claim(&user, &input, now + TTL - Duration::from_secs(1))
            .unwrap();
        assert!(store.claim(&user, &input, now).is_err());
        assert!(store.consume(user.id, ticket, now + TTL).is_err());
        store.begin(&user, now);
        assert!(store.consume(user.id, ticket, now).is_err());
    }
}
