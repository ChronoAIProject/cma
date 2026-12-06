//! Console form fields and safe values for re-rendering.

use std::collections::HashMap;

/// Fields that carry a secret: never kept, never re-rendered.
pub const SECRET_FIELDS: &[&str] = &[
    "telegram_bot_token",
    "telegram_webhook_secret",
    "channel_key",
    "hmac_secret",
];
/// The non-secret fields of a submitted form, to re-render it.
#[derive(Debug, Clone, Default)]
pub struct Submitted {
    values: HashMap<String, String>,
}

impl Submitted {
    pub fn of(form: &[u8]) -> Self {
        let values = url::form_urlencoded::parse(form)
            .filter(|(name, _)| name != "csrf" && !SECRET_FIELDS.contains(&name.as_ref()))
            .map(|(name, value)| (name.into_owned(), value.into_owned()))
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

/// A form's fields, each given at most once.
pub struct Fields(HashMap<String, String>);

impl Fields {
    pub fn of(form: &[u8]) -> Result<Self, &'static str> {
        let mut fields = HashMap::new();
        for (name, value) in url::form_urlencoded::parse(form) {
            if fields
                .insert(name.into_owned(), value.into_owned())
                .is_some()
            {
                return Err("This form could not be read. Reload the page and try again.");
            }
        }
        Ok(Self(fields))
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

    /// The raw non-empty value as typed (untrimmed); empty is absent.
    pub fn raw_non_empty(&self, name: &str) -> Option<&str> {
        self.0
            .get(name)
            .filter(|value| !value.is_empty())
            .map(String::as_str)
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
