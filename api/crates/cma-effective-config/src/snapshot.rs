use crate::canonical::{self, SCHEMA_VERSION};
use crate::descriptor::{Descriptor, Kind, Registry, Service};
use crate::observation::{Code, Row};
use crate::redaction::{MAX_ORIGIN, MAX_ORIGINS};
use crate::Recorder;
use serde::Serialize;
use std::{
    collections::BTreeSet,
    sync::{Arc, OnceLock},
};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use uuid::Uuid;

pub const MAX_SNAPSHOT_BYTES: usize = 192 * 1024;
const EVENT_PREFIX: &[u8] =
    br#"{"event":"effective_config","level":"INFO","target":"cma_effective_config","payload":"#;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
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
    pub(crate) snapshot_id: Uuid,
    pub(crate) captured_at: String,
}

impl StartupMetadata {
    pub fn current(build_revision: &str) -> Result<Self, EncodeError> {
        Self::at(build_revision, Uuid::new_v4(), OffsetDateTime::now_utc())
    }

    pub fn at(
        build_revision: &str,
        snapshot_id: Uuid,
        captured_at: OffsetDateTime,
    ) -> Result<Self, EncodeError> {
        let build_revision = if matches!(build_revision.len(), 40 | 64)
            && build_revision.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            build_revision.to_ascii_lowercase()
        } else {
            "unknown".into()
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

#[derive(Serialize)]
pub(crate) struct Coverage {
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
    pub(crate) metadata: StartupMetadata,
    pub(crate) effective_hash: String,
    pub(crate) coverage: Coverage,
}

impl SanitizedSnapshot {
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub const fn hash_complete(&self) -> bool {
        self.hash_complete
    }

    pub fn event_line(&self) -> Vec<u8> {
        let mut line = Vec::with_capacity(EVENT_PREFIX.len() + self.bytes.len() + 2);
        line.extend_from_slice(EVENT_PREFIX);
        line.extend_from_slice(&self.bytes);
        line.extend_from_slice(b"}\n");
        line
    }
}

pub trait SnapshotReader: Send + Sync {
    fn startup_snapshot(&self) -> Option<Arc<SanitizedSnapshot>>;
}

/// Installation and ownership of emission go to the same caller, even if
/// several startup attempts race. Readers only see a fully encoded snapshot.
#[derive(Default)]
pub struct StartupSnapshotCell(OnceLock<Arc<SanitizedSnapshot>>);

impl StartupSnapshotCell {
    pub const fn new() -> Self {
        Self(OnceLock::new())
    }

    pub fn install(&self, snapshot: SanitizedSnapshot) -> Option<Arc<SanitizedSnapshot>> {
        let snapshot = Arc::new(snapshot);
        self.0.set(snapshot.clone()).ok().map(|()| snapshot)
    }
}

impl SnapshotReader for StartupSnapshotCell {
    fn startup_snapshot(&self) -> Option<Arc<SanitizedSnapshot>> {
        self.0.get().cloned()
    }
}

impl Registry {
    fn sorted(self) -> Result<Vec<&'static Descriptor>, EncodeError> {
        let mut descriptors = self.descriptors.to_vec();
        descriptors.sort_unstable_by_key(|descriptor| descriptor.name);
        let names: BTreeSet<_> = descriptors
            .iter()
            .map(|descriptor| descriptor.name)
            .collect();
        if names.len() != descriptors.len()
            || descriptors.iter().any(|descriptor| {
                !descriptor.valid()
                    || descriptor
                        .dependencies
                        .iter()
                        .any(|name| *name == descriptor.name || !names.contains(name))
            })
        {
            return Err(EncodeError::InvalidRegistry);
        }
        Ok(descriptors)
    }

    /// Bound the normal row, its potential unresolved-name entry, and the
    /// fixed metadata. Encoding separately checks the worst error output.
    pub fn max_snapshot_bytes(self) -> Result<usize, EncodeError> {
        let bytes = self
            .sorted()?
            .iter()
            .try_fold(1024_usize, |total, descriptor| {
                total
                    .checked_add(row_bound(descriptor))
                    .ok_or(EncodeError::RegistryTooLarge)
            })?;
        if bytes > MAX_SNAPSHOT_BYTES {
            return Err(EncodeError::RegistryTooLarge);
        }
        Ok(bytes)
    }
}

fn row_bound(descriptor: &Descriptor) -> usize {
    let value = if descriptor.protected() {
        10
    } else {
        match descriptor.kind {
            Kind::HttpOrigin => MAX_ORIGIN,
            Kind::HttpOriginList => (MAX_ORIGIN + 3) * MAX_ORIGINS + 2,
            _ => 40,
        }
    };
    let dependencies: usize = descriptor
        .dependencies
        .iter()
        .map(|name| name.len() + 3)
        .sum();
    210 + descriptor.name.len() * 2 + descriptor.kind.name().len() + value + dependencies
}

impl Recorder {
    pub fn freeze(mut self, metadata: StartupMetadata) -> Result<SanitizedSnapshot, EncodeError> {
        self.registry.max_snapshot_bytes()?;
        let registry = self.registry.sorted()?;
        let mut unresolved_public = Vec::new();
        let mut rows = Vec::with_capacity(registry.len());
        for descriptor in &registry {
            let row = self.row(descriptor);
            if !descriptor.protected() && (row.state == "deferred" || row.redacted) {
                unresolved_public.push(descriptor.name);
            }
            rows.push(row);
        }
        let service = self.registry.service;
        let registry_hash =
            canonical::registry(service, &registry).map_err(|_| EncodeError::Encoding)?;
        let effective_hash =
            canonical::effective(service, &rows).map_err(|_| EncodeError::Encoding)?;
        let fingerprint =
            canonical::inventory(service, &rows).map_err(|_| EncodeError::Encoding)?;
        let hash_complete = unresolved_public.is_empty() && self.errors.is_empty();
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
        if bytes.len() + EVENT_PREFIX.len() + 2 > MAX_SNAPSHOT_BYTES {
            return Err(EncodeError::SnapshotTooLarge);
        }
        Ok(SanitizedSnapshot {
            bytes: bytes.into_boxed_slice(),
            hash_complete,
            metadata: wire.metadata,
            effective_hash: wire.effective_hash,
            coverage: wire.coverage,
        })
    }
}
