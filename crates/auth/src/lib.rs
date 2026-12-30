//! Password handling and process-local sessions for individual accounts.
#![forbid(unsafe_code)]

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use anyhow::{Result, anyhow};
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier, password_hash::SaltString};
use tokio::sync::Semaphore;

// Bound both memory and CPU spent on concurrent Argon2 operations. The job owns
// the permit so dropping the requesting connection cannot free it prematurely.
static PASSWORD_JOBS: Semaphore = Semaphore::const_new(2);

async fn password_job<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    let permit = PASSWORD_JOBS.acquire().await?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        work()
    })
    .await?
}

/// Create a salted Argon2id PHC string suitable for storage in the database.
pub async fn hash_password(password: String) -> Result<String> {
    password_job(move || {
        let salt = SaltString::encode_b64(&rand::random::<[u8; 16]>())
            .map_err(|err| anyhow!("could not encode salt: {err}"))?;
        Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .map(|hash| hash.to_string())
            .map_err(|err| anyhow!("password hashing failed: {err}"))
    })
    .await
}

/// Reject incorrect credentials, malformed hashes and failed worker jobs.
pub async fn verify_password(hash: String, password: String) -> bool {
    password_job(move || {
        Ok(PasswordHash::new(&hash).is_ok_and(|parsed| {
            Argon2::default()
                .verify_password(password.as_bytes(), &parsed)
                .is_ok()
        }))
    })
    .await
    .unwrap_or(false)
}

const SESSION_TTL: Duration = Duration::from_secs(12 * 60 * 60);
const MAX_SESSIONS: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Identity {
    pub id: i64,
    pub version: i64,
}

#[derive(Clone, Copy)]
struct Session {
    identity: Identity,
    expires: Instant,
}

/// Clones share the same revocation state. Restarting the service ends all sessions.
#[derive(Clone, Default)]
pub struct Sessions {
    expirations: Arc<Mutex<HashMap<String, Session>>>,
}

impl Sessions {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Session>> {
        self.expirations.lock().unwrap_or_else(|poisoned| {
            let mut sessions = poisoned.into_inner();
            sessions.clear();
            self.expirations.clear_poison();
            sessions
        })
    }

    /// Issue a cookie-safe 256-bit token with a fixed twelve-hour lifetime.
    pub fn create(&self, identity: Identity) -> String {
        let bytes = rand::random::<[u8; 32]>();
        let mut id = String::with_capacity(64);
        const HEX: &[u8] = b"0123456789abcdef";
        for byte in bytes {
            id.push(HEX[usize::from(byte >> 4)] as char);
            id.push(HEX[usize::from(byte & 15)] as char);
        }
        let mut sessions = self.lock();
        let now = Instant::now();
        sessions.retain(|_, item| item.expires > now);
        let own = sessions
            .values()
            .filter(|item| item.identity.id == identity.id)
            .count();
        if own >= MAX_SESSIONS || sessions.len() >= 4096 {
            let oldest = sessions
                .iter()
                .filter(|(_, item)| own < MAX_SESSIONS || item.identity.id == identity.id)
                .min_by_key(|(_, item)| item.expires)
                .map(|(key, _)| key.clone());
            if let Some(key) = oldest {
                sessions.remove(&key);
            }
        }
        sessions.insert(
            id.clone(),
            Session {
                identity,
                expires: now + SESSION_TTL,
            },
        );
        id
    }

    /// Validate a supplied token without extending its lifetime.
    pub fn identity(&self, id: &str) -> Option<Identity> {
        if id.len() != 64 {
            return None;
        }
        let mut sessions = self.lock();
        let entry = *sessions.get(id)?;
        if entry.expires <= Instant::now() {
            sessions.remove(id);
            return None;
        }
        Some(entry.identity)
    }

    pub fn revoke_user(&self, user_id: i64) {
        self.lock().retain(|_, item| item.identity.id != user_id);
    }

    /// End one session, even if another request created it.
    pub fn revoke(&self, id: &str) {
        self.lock().remove(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const FIRST: Identity = Identity { id: 1, version: 1 };

    #[test]
    fn account_revocation_leaves_other_users_signed_in() {
        let sessions = Sessions::default();
        let a = sessions.create(FIRST);
        let b = sessions.create(FIRST);
        let second = Identity { id: 2, version: 3 };
        let c = sessions.create(second);
        sessions.clone().revoke_user(FIRST.id);
        assert!(sessions.identity(&a).is_none() && sessions.identity(&b).is_none());
        assert!(sessions.identity(&c) == Some(second));
    }

    #[tokio::test]
    async fn passwords_round_trip_and_mismatches_fail() {
        let password = String::from("测试用口令-9!");
        let hash = hash_password(password.clone()).await.unwrap();
        assert!(hash.starts_with("$argon2id$"));
        assert!(verify_password(hash.clone(), password).await);
        assert!(!verify_password(hash, "different".into()).await);
    }

    #[tokio::test]
    async fn invalid_hash_fails_closed() {
        assert!(!verify_password("broken".into(), String::new()).await);
    }

    #[test]
    fn revocation_propagates_to_clones_without_affecting_other_logins() {
        let sessions = Sessions::default();
        let id = sessions.create(FIRST);
        let other = sessions.create(FIRST);
        assert_eq!(id.len(), 64);
        assert!(id.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert!(sessions.identity(&id).is_some());
        sessions.clone().revoke(&id);
        assert!(sessions.identity(&id).is_none());
        assert!(sessions.identity(&other).is_some());
    }

    #[test]
    fn expired_sessions_are_rejected_and_pruned() {
        let sessions = Sessions::default();
        let id = sessions.create(FIRST);
        sessions.lock().get_mut(&id).unwrap().expires = Instant::now();
        assert!(sessions.identity(&id).is_none());
        assert!(sessions.lock().is_empty());
    }

    #[test]
    fn sessions_are_bounded_and_oldest_is_removed_first() {
        let sessions = Sessions::default();
        let id = sessions.create(FIRST);
        sessions.lock().get_mut(&id).unwrap().expires = Instant::now() + Duration::from_secs(60);
        for _ in 0..MAX_SESSIONS {
            let recent = sessions.create(FIRST);
            assert!(sessions.identity(&recent).is_some());
        }
        assert!(sessions.identity(&id).is_none());
        assert_eq!(sessions.lock().len(), MAX_SESSIONS);
    }
}
