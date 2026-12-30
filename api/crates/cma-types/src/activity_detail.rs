//! Allowlisted, bounded metadata for activity records.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("activity_detail_spec.rs");
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

mod plan;
use plan::*;

/// A reviewed metadata field that is safe to persist in an activity record.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DetailKey {
    Runtime,
    Model,
    ResourceName,
    Subject,
    ServiceId,
    SkillId,
    Cursor,
    Limit,
    Status,
    Setting,
    CorrelationId,
    AuthorizationGrantId,
    Revision,
    ProfileKind,
    Visibility,
    ActivityChannel,
    RequestId,
    RequestMethod,
    RequestRoute,
    CredentialKind,
    ActorScope,
    ScopeOwner,
    HttpStatus,
    DurationMs,
    GatewayAuditWriter,
}

impl DetailKey {
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures detail_label(self, r)))]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Runtime => "runtime",
            Self::Model => "model",
            Self::ResourceName => "resource_name",
            Self::Subject => "subject",
            Self::ServiceId => "service_id",
            Self::SkillId => "skill_id",
            Self::Cursor => "cursor",
            Self::Limit => "limit",
            Self::Status => "status",
            Self::Setting => "setting",
            Self::CorrelationId => "correlation_id",
            Self::AuthorizationGrantId => "authorization_grant_id",
            Self::Revision => "revision",
            Self::ProfileKind => "profile_kind",
            Self::Visibility => "visibility",
            Self::ActivityChannel => "activity_channel",
            Self::RequestId => "request_id",
            Self::RequestMethod => "request_method",
            Self::RequestRoute => "request_route",
            Self::CredentialKind => "credential_kind",
            Self::ActorScope => "actor_scope",
            Self::ScopeOwner => "scope_owner",
            Self::HttpStatus => "http_status",
            Self::DurationMs => "duration_ms",
            Self::GatewayAuditWriter => "gateway_audit_writer",
        }
    }
}

/// Metadata whose keys and value size are constrained before persistence.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ActivityDetail(BTreeMap<DetailKey, String>);

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl Default for ActivityDetail {
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures default_detail(entries(&r))))]
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}

impl ActivityDetail {
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures empty_detail(entries(&r))))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn new() -> Self {
        Self::default()
    }

    // formal: core — Replace one value with the longest UTF-8 prefix of at most 512 bytes and preserve every other entry. | activity_detail::plan::write
    pub fn record(&mut self, key: DetailKey, value: impl Into<String>) {
        let mut value = value.into();
        let (key, end) = write(key, value.as_bytes());
        value.truncate(end);
        self.0.insert(key, value);
    }

    // formal: core — Return a value only when the key is present, using the same order for keys and values. | activity_detail::plan::find
    pub fn get(&self, key: DetailKey) -> Option<&str> {
        let keys: Vec<_> = self.0.keys().copied().collect();
        let index = plan::find(&keys, key)?;
        self.0.values().nth(index).map(String::as_str)
    }

    // formal: core — Keep only the eight request fields, preserving present values and omitting missing keys. | activity_detail::plan::summary
    pub fn request_summary(&self) -> Self {
        let keys: Vec<_> = self.0.keys().copied().collect();
        let mask = plan::summary(&keys);
        Self(
            self.0
                .iter()
                .filter(|(k, _)| plan::selected(mask, **k))
                .map(|(&k, v)| (k, v.clone()))
                .collect(),
        )
    }

    // formal: core — Replace known entries in input order with bounded values and warn once per unknown key. | activity_detail::plan::load
    pub fn from_stored(entries: impl IntoIterator<Item = (String, String)>) -> Self {
        let mut detail = Self::new();
        for (name, mut value) in entries {
            match plan::load(&name, value.as_bytes()) {
                plan::Load::Write(key, end) => {
                    value.truncate(end);
                    detail.0.insert(key, value);
                }
                plan::Load::Warn => {
                    tracing::warn!(key = %name, "dropped an unrecognized activity-detail key")
                }
            }
        }
        detail
    }
}

impl Serialize for ActivityDetail {
    // formal: core — Emit reviewed keys with their corresponding values in map order and propagate serializer errors. | activity_detail::plan::emit
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        let keys: Vec<_> = self.0.keys().copied().collect();
        let mut values = self.0.values();
        let mut sent = 0;
        while let Some((i, label)) = plan::emit(&keys, sent) {
            map.serialize_entry(label, values.next().expect("one value per map key"))?;
            sent = i + 1;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for ActivityDetail {
    // formal: blocked — Forward string-map decode errors and load successful entries through the detail rules.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = BTreeMap::<String, String>::deserialize(deserializer)?;
        Ok(Self::from_stored(raw))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_keys_are_dropped_and_values_are_bounded() {
        let detail = ActivityDetail::from_stored([
            ("resource_name".into(), "é".repeat(400)),
            ("authorization".into(), "secret".into()),
        ]);
        let value = detail.get(DetailKey::ResourceName).unwrap();
        assert!(value.len() <= MAX_DETAIL_VALUE);
        assert!(value.chars().all(|character| character == 'é'));
        assert!(!serde_json::to_string(&detail).unwrap().contains("secret"));
    }
}
