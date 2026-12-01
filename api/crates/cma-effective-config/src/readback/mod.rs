//! Read-only projection of one operation's captured effective runtime policy.

mod digest;
mod wire;

#[cfg(test)]
mod tests;

use std::{
    env::VarError,
    time::{Duration, Instant},
};

use cma_runtime_policy::{RegistryV1, RuntimePolicyReader, RuntimeSwitchKey, Scope};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use uuid::Uuid;

use crate::{
    Descriptor, EncodeError, Mode, ProcessEnv, Recorder, Registry, SanitizedSnapshot, Service,
    Setting,
};
use wire::{Binding, Coverage, CoverageReason, Decision, Deployment, Readback, Runtime, Startup};

pub const MAX_READBACK_BYTES: usize = 256 * 1024;

/// Control the presentation extension separately from the original startup snapshot.
pub fn load_gate(
    service: Service,
    setting: &'static Setting<bool>,
    descriptors: &'static [&'static Descriptor],
) -> Option<bool> {
    let mut recorder = Recorder::new(Registry::new(service, descriptors), Mode::Execution);
    parse_gate(ProcessEnv::unicode().read(setting, &mut recorder))
}

fn parse_gate(input: Result<String, VarError>) -> Option<bool> {
    match input.as_deref() {
        Ok("true") => Some(true),
        Ok("false") | Err(VarError::NotPresent) => Some(false),
        _ => None,
    }
}

/// Construct once during service startup. Clones retain the incarnation and clock.
#[derive(Clone)]
pub struct ReadbackProcess {
    instance: Uuid,
    started: Instant,
    scope: Scope,
}

impl ReadbackProcess {
    pub fn new(scope: Scope, started: Instant) -> Self {
        Self {
            instance: Uuid::new_v4(),
            started,
            scope,
        }
    }

    pub fn encode(
        &self,
        startup: &SanitizedSnapshot,
        reader: &dyn RuntimePolicyReader,
    ) -> Result<Vec<u8>, EncodeError> {
        self.encode_at(startup, reader, Instant::now(), OffsetDateTime::now_utc())
    }

    fn encode_at(
        &self,
        startup: &SanitizedSnapshot,
        reader: &dyn RuntimePolicyReader,
        now: Instant,
        wall: OffsetDateTime,
    ) -> Result<Vec<u8>, EncodeError> {
        let policy = reader.for_operation(now);
        let observed_at = wall.format(&Rfc3339).map_err(|_| EncodeError::Metadata)?;
        // Ownership is narrower than the AM cell's authority scope.
        let mut keys: Vec<_> = RegistryV1::keys(self.scope)
            .filter(|key| key.spec().owner == self.scope)
            .collect();
        keys.sort_unstable_by_key(|key| key.spec().name);
        let mut coverage = Coverage {
            complete_for_keys: Vec::new(),
            unknown_keys: Vec::new(),
            reason_codes: vec![CoverageReason::RuntimeKeysOnly],
        };
        if !startup.hash_complete() {
            coverage
                .reason_codes
                .push(CoverageReason::StartupCoverageIncomplete);
        }
        let mut values = Vec::with_capacity(keys.len());
        for &key in &keys {
            if let Some(value) = policy.enabled(key) {
                let decision = match key {
                    RuntimeSwitchKey::OutboundMessages if policy.allows_new_outbound() => {
                        Decision::Allowed
                    }
                    RuntimeSwitchKey::OutboundMessages => Decision::Denied,
                    _ => Decision::NotApplicable,
                };
                values.push(wire::Value {
                    key,
                    value,
                    source: policy.source(),
                    decision,
                });
                coverage.complete_for_keys.push(key);
            } else {
                coverage.unknown_keys.push(key);
            }
        }
        if !coverage.unknown_keys.is_empty() {
            coverage
                .reason_codes
                .push(CoverageReason::RuntimeKeyUnavailable);
        }
        let readback = Readback {
            catalog_version: RegistryV1::VERSION,
            catalog_digest: digest::catalog(self.scope, &keys)?,
            process_instance: self.instance,
            startup_snapshot_id: startup.metadata.snapshot_id,
            observed_at: &observed_at,
            process_uptime_ms: millis(now.saturating_duration_since(self.started)),
            deployment: Deployment {
                generation: (),
                binding: Binding::Unknown,
            },
            startup: Startup {
                digest: &startup.effective_hash,
                captured_at: &startup.metadata.captured_at,
                coverage: &startup.coverage,
            },
            runtime: Runtime {
                source: policy.source(),
                version: policy.version(),
                freshness: policy.freshness(),
                source_age_ms: policy.source_age().map(millis),
                observed_at: &observed_at,
                effective_digest: digest::runtime(self.scope, &values)?,
                values,
            },
            coverage,
        };
        encode_extension(startup.bytes(), &readback, MAX_READBACK_BYTES)
    }
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

fn encode_extension(
    startup: &[u8],
    extension: &impl serde::Serialize,
    limit: usize,
) -> Result<Vec<u8>, EncodeError> {
    // These are frozen bytes from the startup encoder's nonempty JSON object.
    // Keep all of that encoding, including the original canonical hashes.
    let startup = startup.strip_suffix(b"}").ok_or(EncodeError::Encoding)?;
    let field = br#","readback_v1":"#;
    let extension = serde_json::to_vec(extension).map_err(|_| EncodeError::Encoding)?;
    let len = startup.len() + field.len() + extension.len() + 1;
    if len > limit {
        return Err(EncodeError::SnapshotTooLarge);
    }
    let mut bytes = Vec::with_capacity(len);
    bytes.extend_from_slice(startup);
    bytes.extend_from_slice(field);
    bytes.extend_from_slice(&extension);
    bytes.push(b'}');
    Ok(bytes)
}
