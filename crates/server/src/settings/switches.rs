//! Public group schemas. Only explicit overrides can replace a flat value or
//! a deployment's comment policy. Never write the synthesized defaults back.
use super::*;
use rosetta_database::Review;
use serde_json::Map;

#[derive(Clone, Copy)]
pub(crate) enum Group {
    Features,
    Comments,
}

impl Group {
    pub(crate) fn parse(name: &str) -> Option<Self> {
        match name {
            "features" => Some(Self::Features),
            "comments" => Some(Self::Comments),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Features => "features",
            Self::Comments => "comments",
        }
    }

    fn defaults(self) -> Value {
        match self {
            Self::Features => json!({
                "enable_registration":true, "enable_rss":true, "enable_search":true,
                "enable_sitemap":true, "enable_guestbook":true, "enable_dark_mode":true,
                "enable_like_button":true, "enable_share_buttons":true,
                "enable_reading_progress":true, "enable_captcha":false, "enable_friend_apply":false
            }),
            Self::Comments => json!({
                "enable":true, "require_approval":false, "allow_guest":true,
                "max_length":3000, "enable_antispam":true, "enable_nested":true
            }),
        }
    }

    fn valid(default: &Value, value: &Value) -> bool {
        if default.is_boolean() {
            value.is_boolean()
        } else {
            value.as_u64().is_some_and(|n| (100..=5000).contains(&n))
        }
    }

    pub(super) fn load(self, rows: &[(String, String)]) -> Map<String, Value> {
        let defaults = self.defaults();
        let mut values = object(rows, self.name());
        values.retain(|key, value| {
            // Older /api/config aliases are read-only and never enter the group schema.
            if matches!(self, Self::Features)
                && matches!(key.as_str(), "enable_bing_wallpaper" | "enable_rss_feed")
            {
                return value.is_boolean();
            }
            defaults.get(key).is_some_and(|d| Self::valid(d, value))
        });
        for (key, raw) in rows {
            if let Some((group, field)) = key.split_once('.')
                && group == self.name()
                && let Some(default) = defaults.get(field)
                && let Ok(value) = serde_json::from_str(raw)
                && Self::valid(default, &value)
            {
                values.insert(field.to_owned(), value);
            }
        }
        values
    }

    fn overrides(self, site: &Stored) -> &Map<String, Value> {
        match self {
            Self::Features => &site.features,
            Self::Comments => &site.comments,
        }
    }

    pub(crate) fn view(self, site: &Stored) -> Value {
        let mut data = self.defaults();
        for (key, value) in self.overrides(site) {
            if let Some(field) = data.get_mut(key) {
                *field = value.clone();
            }
        }
        data
    }

    pub(crate) async fn patch(
        self,
        s: App,
        actor: Staff,
        headers: HeaderMap,
        payload: Value,
    ) -> Result<Response> {
        let Value::Object(input) = payload else {
            return Ok((Status::BAD_REQUEST, Failure::Invalid).into_response());
        };
        let defaults = self.defaults();
        let mut edits = BTreeMap::new();
        for (key, value) in input {
            let Some(default) = defaults.get(&key) else {
                continue;
            };
            if !Self::valid(default, &value) {
                return Ok((Status::BAD_REQUEST, Failure::Invalid).into_response());
            }
            edits.insert(key, value);
        }
        let _guard = s.active_staff_lock(actor, &headers).await?;
        let before = s.seo_config.read(&s.db).await?;
        let previous = self.view(&before.site);
        let group = self.name();
        let mut changed = Vec::new();
        let mut fields = Fields::new();
        for (key, value) in edits {
            if self.overrides(&before.site).get(&key) != Some(&value) {
                fields.insert(format!("{group}.{key}"), value.to_string());
                if previous[&key] != value {
                    changed.push(key);
                }
            }
        }
        let after = s.save_config(&fields).await?;
        Ok(Json(json!({
            "success":true, "group":group, "data":self.view(&after.site), "changed":changed
        }))
        .into_response())
    }
}

impl Stored {
    pub(crate) fn rss_enabled(&self) -> bool {
        self.features
            .get("enable_rss")
            .and_then(Value::as_bool)
            .unwrap_or(true)
    }

    pub(crate) fn sitemap_enabled(&self) -> bool {
        self.features
            .get("enable_sitemap")
            .and_then(Value::as_bool)
            .unwrap_or(true)
    }

    fn policy(&self, mut policy: CommentPolicy) -> CommentPolicy {
        let flag = |name: &str, fallback| {
            self.comments
                .get(name)
                .and_then(Value::as_bool)
                .unwrap_or(fallback)
        };
        policy.enabled = flag("enable", policy.enabled);
        policy.guests = flag("allow_guest", policy.guests);
        policy.nested = flag("enable_nested", policy.nested);
        policy.antispam = flag("enable_antispam", policy.antispam);
        policy.captcha = self
            .features
            .get("enable_captcha")
            .and_then(Value::as_bool)
            .unwrap_or(policy.captcha);
        if let Some(limit) = self.comments.get("max_length").and_then(Value::as_u64) {
            // Both CommentBase and the Rust writer enforce a separate 3000-character limit.
            policy.max_length = limit.min(3000) as usize;
        }
        if let Some(required) = self
            .comments
            .get("require_approval")
            .and_then(Value::as_bool)
        {
            policy.review = if required {
                Review::Required
            } else {
                Review::Automatic
            };
        }
        policy
    }
}

impl Service {
    pub(crate) async fn current_comment_policy(&self) -> Result<CommentPolicy> {
        let config = self.seo_config.read(&self.db).await?;
        Ok(config.site.policy(self.comment_policy))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sparse_overrides_preserve_deployment_policy_and_control_antispam() {
        let startup = CommentPolicy {
            guests: false,
            max_length: 80,
            captcha: true,
            review: Review::Required,
            ..Default::default()
        };
        let site = Stored::from_rows(&[
            ("features".into(), "invalid".into()),
            (
                "comments".into(),
                r#"{"enable_antispam":false,"max_length":"500"}"#.into(),
            ),
        ]);
        let policy = site.policy(startup);
        assert!(!policy.guests && policy.captcha && !policy.antispam);
        assert_eq!(policy.max_length, 80);
        assert!(matches!(policy.review, Review::Required));
        let next = Stored::from_rows(&[
            ("comments.enable_antispam".into(), "true".into()),
            ("comments.require_approval".into(), "false".into()),
        ])
        .policy(startup);
        assert!(next.antispam);
        assert!(matches!(next.review, Review::Automatic));
    }
}
