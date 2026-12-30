//! The reset never authenticates the target or replaces the operator's session.
use super::*;
use axum::extract::rejection::FormRejection;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Reset {
    version: i64,
    new_password: String,
    confirm_password: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Legacy {
    new_password: String,
}

impl Service {
    async fn reset_target(&self, actor: Staff, id: i64, version: Option<i64>) -> Result<User> {
        actor.require_super()?;
        if id == actor.id {
            return Err(Failure::SelfReset);
        }
        let target = self.db.user(id).await?.ok_or(Failure::Missing)?;
        if id == 1 || target.role == Role::SuperAdmin {
            return Err(Failure::Denied);
        }
        if version.is_some_and(|v| v != target.version) {
            return Err(Failure::UserChanged);
        }
        Ok(target)
    }

    async fn reset_other(
        &self,
        actor: Staff,
        headers: &HeaderMap,
        id: i64,
        version: Option<i64>,
        password: String,
        confirmation: Option<&str>,
    ) -> Result<i64> {
        let target = self.reset_target(actor, id, version).await?;
        if confirmation.is_some_and(|repeat| repeat != password) {
            return Err(Failure::PasswordMismatch);
        }
        validate_password(&password)?;
        self.limit_verification(&target.username).await?;
        let (user_id, version, hash) = self
            .db
            .credentials(&target.username)
            .await?
            .ok_or(Failure::Missing)?;
        if (user_id, version) != (id, target.version) {
            return Err(Failure::UserChanged);
        }
        if verify_password(hash, password.clone()).await {
            return Err(Failure::SamePassword);
        }
        // Expensive password work runs outside the critical section. Even the
        // unversioned legacy request is pinned to the row read before hashing.
        let next = hash_password(password).await?;
        let _guard = self.staff_lock(actor, None).await?;
        self.current(headers).await?;
        let current = self.reset_target(actor, id, Some(version)).await?;
        if !self.db.reset_password(&current, &next).await? {
            return Err(Failure::UserChanged);
        }
        self.sessions.revoke_user(id);
        Ok(version + 1)
    }
}

pub(super) async fn submit(
    State(s): State<App>,
    actor: Staff,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(input): Json<Reset>,
) -> Result<Response> {
    let version = s
        .reset_other(
            actor,
            &headers,
            id,
            Some(input.version),
            input.new_password,
            input.confirm_password.as_deref(),
        )
        .await?;
    Ok(ok(json!({"id":id, "version":version})).into_response())
}

pub(super) async fn legacy(
    State(s): State<App>,
    actor: Staff,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(input): Json<Legacy>,
) -> Result<Response> {
    s.reset_other(actor, &headers, id, None, input.new_password, None)
        .await?;
    Ok(Json(json!({"success":true,"message":"密码已重置"})).into_response())
}

pub(super) async fn form(
    State(s): State<App>,
    actor: Staff,
    headers: HeaderMap,
    Extension(l): Extension<Lang>,
    Path(id): Path<i64>,
    input: std::result::Result<Form<Reset>, FormRejection>,
) -> Result<Response> {
    let result = match input {
        Ok(Form(input)) if input.confirm_password.is_some() => {
            s.reset_other(
                actor,
                &headers,
                id,
                Some(input.version),
                input.new_password,
                input.confirm_password.as_deref(),
            )
            .await
        }
        Ok(_) => Err(Failure::PasswordMismatch),
        Err(_) => Err(Failure::Invalid),
    };
    match result {
        Ok(version) => Ok(redirect(
            l,
            &format!("/admin/users/{id}/edit?reset={version}"),
        )),
        Err(Failure::Unauthorized) => Ok(redirect(l, "/login")),
        Err(e) => edit_page(&s, l, actor, id, EditFeedback::ResetError(e)).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn signing_out_during_reset_cancels_the_pending_write() -> anyhow::Result<()> {
        let db = Database::connect("sqlite::memory:").await?;
        db.install("Test", "owner", "fixture").await?;
        let old = hash_password(format!("{:032x}", rand::random::<u128>())).await?;
        db.create_user("reader", &old, Role::Subscriber, true)
            .await?;
        let service = Service::new(
            db,
            String::new(),
            OnceLock::new(),
            tokio::sync::broadcast::channel(1).0,
        );
        let actor = Staff {
            id: 1,
            version: 1,
            superuser: true,
        };
        let session = service
            .sessions
            .create(rosetta_auth::Identity { id: 1, version: 1 });
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            format!("rosetta_session={session}").parse()?,
        );
        assert!(service.current(&headers).await.is_ok());
        let lock = service.writes.lock().await;
        let pending = service.reset_other(
            actor,
            &headers,
            2,
            Some(1),
            format!("{:032x}", rand::random::<u128>()),
            None,
        );
        let logout = async {
            // The attempt is recorded after authorization and before Argon2.
            // Hold the write lock until logout, independent of hashing speed.
            while service.attempts.lock().await.is_empty() {
                tokio::task::yield_now().await;
            }
            service.sessions.revoke(&session);
            drop(lock);
        };
        let (result, ()) = tokio::time::timeout(Duration::from_secs(15), async {
            tokio::join!(pending, logout)
        })
        .await?;
        assert!(matches!(result, Err(Failure::Unauthorized)));
        assert_eq!(service.db.user(2).await?.unwrap().version, 1);
        assert!(service.db.password_hash("reader").await?.unwrap() == old);
        Ok(())
    }
}
