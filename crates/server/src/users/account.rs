//! A Rosetta session is an opaque HttpOnly cookie. Never copy it to JSON.
use super::*;
use axum::extract::ConnectInfo;
use std::net::SocketAddr;

pub(super) type Peer = Option<Extension<ConnectInfo<SocketAddr>>>;

pub(super) async fn limit(s: &Service, peer: Peer, action: &str) -> Result<()> {
    let ip = peer
        .map(|Extension(ConnectInfo(addr))| addr.ip())
        .unwrap_or_else(|| std::net::Ipv4Addr::LOCALHOST.into());
    s.limit_verification(&format!("\0{action}:{ip}")).await
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum AccountIssue {
    Closed,
    ResetInvalid,
    Unchanged,
    Taken { email: bool, race: bool },
    Weak,
    Consent,
}

impl AccountIssue {
    pub(crate) fn details(self) -> (Status, &'static str) {
        match self {
            Self::Closed => (Status::FORBIDDEN, "REGISTRATION_DISABLED"),
            Self::ResetInvalid => (Status::UNPROCESSABLE_ENTITY, "RESET_CODE_INVALID"),
            Self::Unchanged => (Status::UNPROCESSABLE_ENTITY, "PASSWORD_UNCHANGED"),
            Self::Taken { email, race } => (
                if race {
                    Status::CONFLICT
                } else {
                    Status::UNPROCESSABLE_ENTITY
                },
                if email {
                    "EMAIL_TAKEN"
                } else {
                    "USERNAME_EXISTS"
                },
            ),
            Self::Weak => (Status::UNPROCESSABLE_ENTITY, "WEAK_PASSWORD"),
            Self::Consent => (Status::UNPROCESSABLE_ENTITY, "CONSENT_REQUIRED"),
        }
    }
    pub(crate) fn message(self, l: Lang) -> &'static str {
        match self {
            Self::Closed => l.text(
                "注册功能已关闭。",
                "Registration is closed.",
                "現在、新規登録はできません。",
                "註冊功能已關閉。",
            ),
            Self::Taken { email: true, .. } => Failure::EmailTaken.message(l),
            Self::Taken { email: false, .. } => Failure::UserTaken.message(l),
            Self::Weak => rosetta_web::password_hint(l),
            Self::Unchanged => Failure::SamePassword.message(l),
            Self::ResetInvalid => l.text(
                "验证码无效或已过期，请重新申请。",
                "Invalid or expired code. Request a new one.",
                "確認コードが無効または期限切れです。再度取得してください。",
                "驗證碼無效或已過期，請重新申請。",
            ),
            Self::Consent => l.text(
                "请先同意服务条款和隐私政策。",
                "Accept the terms and privacy policy to continue.",
                "利用規約とプライバシーポリシーに同意してください。",
                "請先同意服務條款和隱私政策。",
            ),
        }
    }
}

pub(super) fn strong(password: &str) -> Result<()> {
    if !(12..=128).contains(&password.chars().count())
        || !password.bytes().any(|b| b.is_ascii_digit())
        || !password.bytes().any(|b| b.is_ascii_uppercase())
        || !password.bytes().any(|b| b.is_ascii_lowercase())
    {
        return Err(Failure::Account(AccountIssue::Weak));
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Deactivate {
    password: String,
}

pub(super) async fn deactivate(
    State(s): State<App>,
    headers: HeaderMap,
    Json(input): Json<Deactivate>,
) -> Result<Response> {
    let mut user = s.current(&headers).await?;
    if user.id == 1 || user.role == Role::SuperAdmin {
        return Err(Failure::Denied);
    }
    if input.password.is_empty() || input.password.chars().count() > 256 {
        return Err(Failure::Invalid);
    }
    s.limit_verification(&user.username).await?;
    let (_, _, hash) =
        s.db.credentials(&user.username)
            .await?
            .filter(|(id, version, _)| (*id, *version) == (user.id, user.version))
            .ok_or(Failure::UserChanged)?;
    if !verify_password(hash, input.password).await {
        return Err(Failure::WrongPassword);
    }
    let _guard = s.writes.lock().await;
    let current = s.current(&headers).await?;
    if current.id != user.id || current.version != user.version {
        return Err(Failure::UserChanged);
    }
    user.is_active = false;
    s.db.change_access(&user)
        .await?
        .ok_or(Failure::UserChanged)?;
    s.sessions.revoke_user(user.id);
    s.changed();
    tracing::info!(user_id = user.id, "account.deactivated");
    password_message(
        &s,
        language(&headers).text(
            "账户已注销",
            "Account deactivated.",
            "アカウントを停止しました。",
            "帳號已停用",
        ),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Refresh {}

pub(super) async fn refresh(
    State(s): State<App>,
    headers: HeaderMap,
    peer: Peer,
    _input: Option<Json<Refresh>>,
) -> Result<Response> {
    limit(&s, peer, "refresh").await?;
    // Login, logout, access changes and password writes use this same lock.
    // An expired or already rotated session can never create another one.
    let _guard = s.writes.lock().await;
    let user = s.current(&headers).await?;
    let previous = accounts::session(&headers);
    let identity = s.sessions.identity(previous).ok_or(Failure::Unauthorized)?;
    s.sessions.revoke(previous);
    let next = s.sessions.create(identity);
    tracing::info!(user_id = user.id, "account.session_rotated");
    accounts::cookie(
        &s,
        ok(json!({"authenticated":true,"expires_in":43200})).into_response(),
        &next,
    )
}
