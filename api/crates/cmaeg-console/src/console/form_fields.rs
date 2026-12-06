//! Sanitized non-secret console form fields and values for re-rendering.
//!
//! Raw URL-encoded form decoding, duplicate-key rejection, and credential
//! extraction stay in the host runtime so plaintext credentials and CSRF
//! tokens never cross into this crate.

use std::collections::HashMap;

/// Fields that carry a secret: never kept, never re-rendered.
pub const SECRET_FIELDS: &[&str] = &[
    "telegram_bot_token",
    "telegram_webhook_secret",
    "channel_key",
    "hmac_secret",
];

/// Whether a form field name carries a secret or CSRF token and must be
/// stripped before crossing into pure form policy or rendering.
pub fn is_excluded(name: &str) -> bool {
    name == "csrf" || SECRET_FIELDS.contains(&name)
}

/// The non-secret fields of a submitted form, to re-render it.
#[derive(Debug, Clone, Default)]
pub struct Submitted {
    values: HashMap<String, String>,
}

impl Submitted {
    /// Build a re-render snapshot from runtime-decoded non-secret field pairs.
    /// Any secret or CSRF field name is defensively dropped.
    pub fn from_sanitized<I>(pairs: I) -> Self
    where
        I: IntoIterator<Item = (String, String)>,
    {
        let values = pairs
            .into_iter()
            .filter(|(name, _)| !is_excluded(name))
            .collect();
        Self { values }
    }

    /// The form's source type: `telegram`, `nyxid_relay` or `custom`.
    pub fn kind(&self) -> &str {
        self.value("type")
    }

    pub fn value(&self, name: &str) -> &str {
        self.values.get(name).map_or("", String::as_str)
    }
}

/// Runtime-validated, non-secret form fields for structural policy parsing.
pub struct NonSecretFields(HashMap<String, String>);

impl NonSecretFields {
    /// Build non-secret fields from runtime-validated pairs.
    /// Any secret or CSRF field name is defensively dropped.
    pub fn from_sanitized<I>(pairs: I) -> Self
    where
        I: IntoIterator<Item = (String, String)>,
    {
        Self(
            pairs
                .into_iter()
                .filter(|(name, _)| !is_excluded(name))
                .collect(),
        )
    }

    pub fn text(&self, name: &str) -> &str {
        self.0.get(name).map_or("", |value| value.trim())
    }

    pub fn optional(&self, name: &str) -> Option<String> {
        Some(self.text(name).to_owned()).filter(|value| !value.is_empty())
    }

    pub fn required(&self, name: &str, missing: &'static str) -> Result<String, &'static str> {
        self.optional(name).ok_or(missing)
    }

    pub fn checked(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    /// Items separated by commas or line breaks.
    pub fn list(&self, name: &str) -> Vec<String> {
        self.text(name)
            .split([',', '\n'])
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_owned)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_sanitized_defensively_drops_csrf_and_secret_fields() {
        let pairs = [
            ("csrf", "csrf-value"),
            ("type", "telegram"),
            ("bot_id", " 7000000001 "),
            ("telegram_bot_token", "token-value"),
            ("telegram_webhook_secret", "webhook-value"),
            ("channel_key", "channel-value"),
            ("hmac_secret", "hmac-value"),
        ];
        let submitted = Submitted::from_sanitized(
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
        );
        assert_eq!(submitted.kind(), "telegram");
        assert_eq!(submitted.value("bot_id"), " 7000000001 ");
        for name in [
            "csrf",
            "telegram_bot_token",
            "telegram_webhook_secret",
            "channel_key",
            "hmac_secret",
        ] {
            assert_eq!(submitted.value(name), "", "{name}");
        }

        let fields = NonSecretFields::from_sanitized(
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
        );
        assert_eq!(fields.text("bot_id"), "7000000001");
        for name in [
            "csrf",
            "telegram_bot_token",
            "telegram_webhook_secret",
            "channel_key",
            "hmac_secret",
        ] {
            assert_eq!(fields.text(name), "", "{name}");
            assert!(!fields.checked(name), "{name}");
        }
    }
}
