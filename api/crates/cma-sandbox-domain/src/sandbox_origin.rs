use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_origin_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SandboxOrigin {
    Manual,
    Trigger { launch_id: String },
    Lifecycle { operation_id: String },
}

#[derive(Serialize, Deserialize)]
#[serde(
    remote = "SandboxOrigin",
    rename = "SandboxOrigin",
    tag = "type",
    rename_all = "snake_case",
    deny_unknown_fields
)]
enum SandboxOriginWire {
    Manual,
    Trigger { launch_id: String },
    Lifecycle { operation_id: String },
}

impl Serialize for SandboxOrigin {
    // formal: no decision — Use the Serde-derived tags and fields for the origin record.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        SandboxOriginWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for SandboxOrigin {
    // formal: no decision — Use the Serde-derived tags and fields for the origin record.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        SandboxOriginWire::deserialize(deserializer)
    }
}

impl SandboxOrigin {
    /// A generic save preserves the origin namespace and the entire retained identifier.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_origin_equality_rule(self, proposed, result)))]
    pub fn matches_retained(&self, proposed: &Self) -> bool {
        match (self, proposed) {
            (Self::Manual, Self::Manual) => true,
            (Self::Trigger { launch_id: a }, Self::Trigger { launch_id: b })
            | (Self::Lifecycle { operation_id: a }, Self::Lifecycle { operation_id: b }) => {
                a.as_str() == b.as_str()
            }
            _ => false,
        }
    }

    /// Stable admission namespace and identity; manual requests have no replay origin.
    #[cfg_attr(verus_keep_ghost, verus_spec(key => ensures sandbox_origin_replay_rule(self, key)))]
    pub fn replay_key(&self) -> Option<(&'static str, &str)> {
        match self {
            Self::Manual => None,
            Self::Trigger { launch_id } => Some(("trigger", launch_id)),
            Self::Lifecycle { operation_id } => Some(("lifecycle", operation_id)),
        }
    }

    /// Accept manual origin or a nonblank, control-free replay ID of at most 128 bytes.
    #[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures sandbox_origin_valid_rule(self, valid)))]
    pub fn is_valid(&self) -> bool {
        match self.replay_key() {
            None => true,
            Some((_, id)) => valid_origin_text(id),
        }
    }
}

// Rule — A retained replay ID contains non-whitespace text and no C0 or C1 controls.
#[allow(
    clippy::needless_as_bytes,
    reason = "Use Verus's byte-slice length specification"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures valid_origin_text_rule(value@, valid)))]
pub fn valid_origin_text(value: &str) -> bool {
    if value.as_bytes().len() > 128 {
        return false;
    }
    let mut nonblank = false;
    let mut controls = false;
    #[cfg_attr(verus_keep_ghost, verus_spec(scalars =>
        invariant origin_scan(value@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter), nonblank, controls),
        ensures nonblank == origin_has_text(value@, value@.len() as int),
            controls == origin_has_control(value@, value@.len() as int),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter).len()
    ))]
    for scalar in value.chars() {
        nonblank |= !scalar.is_whitespace();
        controls |= matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}');
    }
    nonblank && !controls
}
