//! Use the same single-use challenges as guest comments, with a separate quota.
use super::*;

// Same quota and single-use PNG as the public comment form.
pub(crate) async fn challenge(
    s: &Service,
    peer: likes::Peer,
    l: Lang,
) -> std::result::Result<String, Response> {
    if let Some(reply) =
        likes::throttle(s, &s.captcha_attempts, likes::address(peer), l, true).await
    {
        return Err(reply);
    }
    s.challenges
        .issue()
        .await
        .map(|(key, _)| key)
        .map_err(|e| history::page_error(s, l, e))
}

pub(crate) async fn limit(s: &Service, peer: likes::Peer, l: Lang) -> Option<Response> {
    likes::throttle(s, &s.friend_attempts, likes::address(peer), l, false).await
}

pub(crate) async fn verify(s: &Service, key: &str, code: &str) -> Result<()> {
    s.challenges.consume(key, code).await
}
