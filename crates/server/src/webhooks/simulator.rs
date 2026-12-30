use super::*;
use std::collections::VecDeque;

/// No resolver or transport. Only the reserved example namespaces are accepted.
pub(super) fn target(raw: &str) -> Option<Url> {
    let authority = raw
        .strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))?;
    if authority.starts_with('/')
        || raw.contains(['\\', '<', '>', '@', '#', '?'])
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    let host = url.domain()?;
    if url.port() == Some(0)
        || host.len() > 253
        || !host.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
    {
        return None;
    }
    (host.ends_with(".test")
        || host.ends_with(".example")
        || ["example.com", "example.net", "example.org"]
            .iter()
            .any(|root| host == *root || host.ends_with(&format!(".{root}"))))
    .then_some(url)
}

// This bounded, process-local inbox is the only receiver. No URL, raw payload,
// key, digest or signature is retained here or echoed in simulated responses.
#[derive(Default)]
pub(crate) struct Queue(VecDeque<Envelope>);
struct Envelope {
    endpoint: i64,
    event: String,
    signed: bool,
    bytes: usize,
}

impl Queue {
    pub(super) fn simulate(&mut self, ep: &Endpoint, event: &str, body: &[u8]) -> Receipt {
        let Some(url) =
            target(&ep.url).filter(|_| event == "test" || EVENTS.iter().any(|(k, _)| *k == event))
        else {
            return Receipt {
                status_code: None,
                error: Some("blocked"),
                response_body: None,
            };
        };
        if self.0.len() == 128 {
            self.0.pop_front();
        }
        let envelope = Envelope {
            endpoint: ep.id,
            event: event.to_owned(),
            signed: ep.has_secret,
            bytes: body.len(),
        };
        tracing::debug!(target:"webhooks",endpoint=envelope.endpoint,event=%envelope.event,
            signed=envelope.signed,bytes=envelope.bytes,"synthetic delivery");
        self.0.push_back(envelope);
        let failed = url.domain() == Some("failure.test");
        Receipt {
            status_code: Some(if failed { 503 } else { 202 }),
            error: failed.then_some("HTTP 503"),
            response_body: Some(if failed {
                "simulated failure"
            } else {
                "simulated acceptance"
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rosetta_database::webhooks::Events;

    #[test]
    fn recheck_stored_targets_and_bound_the_simulated_inbox() {
        let mut queue = Queue::default();
        let mut ep = Endpoint {
            id: 1,
            name: "Synthetic".into(),
            url: "http://127.0.0.1/".into(),
            provider: "generic".into(),
            events: Events(vec![]),
            active: true,
            has_secret: true,
            last_triggered_at: None,
            created_at: String::new(),
            updated_at: String::new(),
        };
        let blocked = queue.simulate(&ep, "test", b"{}");
        assert_eq!(blocked.status_code, None);
        assert_eq!(blocked.error, Some("blocked"));
        assert!(target("https:///receiver.test").is_none());
        ep.url = "https://receiver.test/hook".into();
        assert!(queue.simulate(&ep, "unknown", b"{}").error.is_some());
        assert!(queue.0.is_empty());
        for id in 1..=129 {
            ep.id = id;
            let result = queue.simulate(&ep, "test", b"{}");
            assert_eq!(result.status_code, Some(202));
        }
        assert_eq!(queue.0.len(), 128);
        assert_eq!(queue.0[0].endpoint, 2);
        assert!(queue.0[0].signed);
        assert_eq!(queue.0[0].bytes, 2);
    }
}
