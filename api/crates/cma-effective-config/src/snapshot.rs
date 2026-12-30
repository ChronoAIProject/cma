use crate::canonical::{self, SCHEMA_VERSION};
use crate::descriptor::{Descriptor, Registry, Service};
use crate::observation::{Code, Row};
use crate::Recorder;
use crate::{observation::collect_unresolved, observation_rules};
use crate::{registry_rows, snapshot_rules};
use serde::Serialize;
use std::sync::{Arc, OnceLock};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use uuid::Uuid;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

pub use crate::snapshot_rules::MAX_SNAPSHOT_BYTES;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const EVENT_PREFIX: &[u8; 85] =
    br#"{"event":"effective_config","level":"INFO","target":"cma_effective_config","payload":"#;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const EVENT_SUFFIX: &[u8; 2] = b"}\n";
const EVENT_FRAMING_BYTES: usize = EVENT_PREFIX.len() + EVENT_SUFFIX.len();

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum EncodeError {
    InvalidRegistry,
    RegistryTooLarge,
    Metadata,
    Encoding,
    SnapshotTooLarge,
}

#[derive(Serialize)]
pub struct StartupMetadata {
    build_revision: String,
    snapshot_id: Uuid,
    captured_at: String,
}

impl StartupMetadata {
    // formal: core — Supply the current clock and a fresh UUID to the existing checked metadata constructor. | snapshot::canonical_build_revision
    pub fn current(build_revision: &str) -> Result<Self, EncodeError> {
        Self::at(build_revision, Uuid::new_v4(), OffsetDateTime::now_utc())
    }

    // formal: core — Publish the normalized revision or the fallback and format the supplied capture time in UTC. | snapshot::canonical_build_revision
    pub fn at(
        build_revision: &str,
        snapshot_id: Uuid,
        captured_at: OffsetDateTime,
    ) -> Result<Self, EncodeError> {
        let build_revision = match canonical_build_revision(build_revision.as_bytes()) {
            Some(bytes) => String::from_utf8(bytes).map_err(|_| EncodeError::Metadata)?,
            None => "unknown".into(),
        };
        let captured_at = captured_at
            .to_offset(time::UtcOffset::UTC)
            .format(&Rfc3339)
            .map_err(|_| EncodeError::Metadata)?;
        Ok(Self {
            build_revision,
            snapshot_id,
            captured_at,
        })
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures crate::checked_build_revision::build_revision_rule(bytes@, accepted)))]
pub fn valid_build_revision(bytes: &[u8]) -> bool {
    let length = bytes.len();
    if length != 40 && length != 64 {
        return false;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            length == bytes.len(),
            length == 40 || length == 64,
            index <= length,
            forall |i: int| 0 <= i < index ==>
                crate::checked_build_revision::revision_hex_byte(#[trigger] bytes@[i]),
        decreases length - index
    ))]
    while index < length {
        let byte = bytes[index];
        if !(byte.is_ascii_digit() || matches!(byte, b'A'..=b'F' | b'a'..=b'f')) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Preserve every digit and lowercase every hex letter of a full revision.
#[cfg_attr(verus_keep_ghost, verus_spec(revision => ensures crate::checked_build_revision::canonical_revision_rule(bytes@, revision)))]
pub fn canonical_build_revision(bytes: &[u8]) -> Option<Vec<u8>> {
    if !valid_build_revision(bytes) {
        return None;
    }
    let mut revision = Vec::with_capacity(bytes.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= bytes.len(),
            revision@.len() == index,
            forall |position: int| 0 <= position < index ==>
                #[trigger] revision@[position] == crate::checked_build_revision::lower_hex(bytes@[position]),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        revision.push(if (b'A'..=b'F').contains(&byte) {
            byte + 32
        } else {
            byte
        });
        index += 1;
    }
    Some(revision)
}

#[derive(Serialize)]
struct Coverage {
    unresolved_public: Vec<&'static str>,
    errors: Vec<CoverageError>,
}

#[derive(Serialize)]
struct CoverageError {
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<&'static str>,
    code: Code,
}

#[derive(Serialize)]
struct WireSnapshot {
    schema_version: u16,
    service: Service,
    #[serde(flatten)]
    metadata: StartupMetadata,
    registry_hash: String,
    effective_hash: String,
    fingerprint: String,
    hash_complete: bool,
    coverage: Coverage,
    settings: Vec<Row>,
    effects: Vec<Row>,
}

/// Share these bytes between the startup event and the authorized HTTP endpoint.
pub struct SanitizedSnapshot {
    bytes: Box<[u8]>,
    hash_complete: bool,
}

impl SanitizedSnapshot {
    // formal: no decision — Borrow the exact encoded payload bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    // formal: no decision — Return the stored hash completeness flag.
    pub const fn hash_complete(&self) -> bool {
        self.hash_complete
    }

    // formal: core — Frame the exact stored payload with the prescribed startup event bytes. | snapshot::frame_startup_event
    pub fn event_line(&self) -> Vec<u8> {
        frame_startup_event(&self.bytes).expect("sanitized snapshot fits the event budget")
    }
}

// Rule — Frame the unchanged payload as the startup event, including its final newline.
#[cfg_attr(verus_keep_ghost, verus_spec(event => ensures crate::checked_snapshot::startup_event_rule(payload@, event)))]
pub fn frame_startup_event(payload: &[u8]) -> Option<Vec<u8>> {
    let prefix: &[u8] = EVENT_PREFIX;
    let suffix: &[u8] = EVENT_SUFFIX;
    let length = snapshot_rules::framed_event_length(payload.len(), prefix.len() + suffix.len())?;
    Some(snapshot_rules::frame_event(prefix, payload, suffix, length))
}

pub trait SnapshotReader: Send + Sync {
    fn startup_snapshot(&self) -> Option<Arc<SanitizedSnapshot>>;
}

/// Installation and ownership of emission go to the same caller, even if
/// several startup attempts race. Readers only see a fully encoded snapshot.
#[derive(Default)]
pub struct StartupSnapshotCell(OnceLock<Arc<SanitizedSnapshot>>);

impl StartupSnapshotCell {
    // formal: blocked — Initialize an empty startup publication cell. | OnceLock | The library constructor has no resolved call body in the inventory. | observation::snapshot_installation_returns_the_original_bytes_and_first_identity
    pub const fn new() -> Self {
        Self(OnceLock::new())
    }

    // formal: core — Give the original shared snapshot only to the caller whose atomic install succeeded. | snapshot_rules::map_published_snapshot
    pub fn install(&self, snapshot: SanitizedSnapshot) -> Option<Arc<SanitizedSnapshot>> {
        let snapshot = Arc::new(snapshot);
        snapshot_rules::map_published_snapshot(self.0.set(snapshot.clone()).ok(), |()| snapshot)
    }
}

impl SnapshotReader for StartupSnapshotCell {
    // formal: core — Retain the exact stored Arc only when the cell has published a snapshot. | snapshot_rules::map_published_snapshot
    fn startup_snapshot(&self) -> Option<Arc<SanitizedSnapshot>> {
        snapshot_rules::map_published_snapshot(self.0.get(), Arc::clone)
    }
}

impl Registry {
    // formal: blocked — Collect the original descriptors in ascending name order. | slice::sort_unstable_by_key | The standard slice sorting operation and its key callback have no resolved Verus body. The key is the original descriptor name field. | observation::registry_self_edges_fail_and_dependency_order_stays_literal
    fn ordered(self) -> Vec<&'static Descriptor> {
        let mut descriptors = self.descriptors.to_vec();
        descriptors.sort_unstable_by_key(|descriptor| descriptor.name);
        descriptors
    }

    // formal: core — Validate the original ordered descriptors before returning the slice. | registry_rows::validate_sorted
    fn sorted(self) -> Result<Vec<&'static Descriptor>, EncodeError> {
        let descriptors = self.ordered();
        registry_rows::validate_sorted(&descriptors).map_err(|_| EncodeError::InvalidRegistry)?;
        Ok(descriptors)
    }

    /// Bound the normal row, its potential unresolved-name entry, and the
    /// fixed metadata. Encoding separately checks the worst error output.
    // formal: core — Validate and measure the original ordered registry. | registry_rows::checked_registry_bound
    pub fn max_snapshot_bytes(self) -> Result<usize, EncodeError> {
        registry_rows::checked_registry_bound(&self.ordered())
    }
}

impl Recorder {
    // formal: core — Encode the original ordered and redacted snapshot and refuse a payload that exceeds the framed event budget. | snapshot_rules::framed_event_length
    pub fn freeze(mut self, metadata: StartupMetadata) -> Result<SanitizedSnapshot, EncodeError> {
        self.registry.max_snapshot_bytes()?;
        let registry = self.registry.sorted()?;
        let mut rows = Vec::with_capacity(registry.len());
        for descriptor in &registry {
            rows.push(self.row(descriptor));
        }
        let unresolved_public = collect_unresolved(&rows);
        let service = self.registry.service;
        let registry_hash =
            canonical::registry(service, &registry).map_err(|_| EncodeError::Encoding)?;
        let effective_hash =
            canonical::effective(service, &rows).map_err(|_| EncodeError::Encoding)?;
        let fingerprint =
            canonical::inventory(service, &rows).map_err(|_| EncodeError::Encoding)?;
        let hash_complete =
            observation_rules::hash_complete(unresolved_public.len(), self.errors.len());
        let errors = self
            .errors
            .into_iter()
            .map(|(name, code)| CoverageError { name, code })
            .collect();
        let (effects, settings) = rows.into_iter().partition(|row| row.effect);
        let wire = WireSnapshot {
            schema_version: SCHEMA_VERSION,
            service,
            metadata,
            registry_hash,
            effective_hash,
            fingerprint,
            hash_complete,
            coverage: Coverage {
                unresolved_public,
                errors,
            },
            settings,
            effects,
        };
        let bytes = serde_json::to_vec(&wire).map_err(|_| EncodeError::Encoding)?;
        snapshot_rules::framed_event_length(bytes.len(), EVENT_FRAMING_BYTES)
            .ok_or(EncodeError::SnapshotTooLarge)?;
        Ok(SanitizedSnapshot {
            bytes: bytes.into_boxed_slice(),
            hash_complete,
        })
    }
}
