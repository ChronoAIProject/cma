//! Bounded plaintext storage for the future admitted native file worker.

use std::{
    fs::File,
    io::{Read, Seek as _},
};

use layer3_adapter::ingress_budget::{
    sizing, AdmissionRefusal, AllocationPlan, IngressClass, IngressOwnershipPolicy,
    ReservationBundle, SharedOwned,
};
use zeroize::Zeroizing;

use super::{SecretValue, SubscriptionError, SubscriptionTokens};
use crate::connections::subscription_tokens::CacheDecodeError;

const MAX_CACHE_BYTES: usize = crate::rules::NATIVE_CACHE_BYTES as usize;
const READ_BYTES: usize = MAX_CACHE_BYTES + 1;

/// This owns only the byte buffer and returned cache. The caller must supply
/// an opened handle tied to its private home, plus blocking-work/cleanup custody.
/// In particular, moving this into ordinary spawn_blocking is not sufficient.
pub(super) struct CacheRead {
    bytes: Zeroizing<Vec<u8>>,
    storage: ReservationBundle,
    policy: IngressOwnershipPolicy,
}

#[cfg_attr(
    all(
        not(test),
        not(all(
            any(
                all(target_os = "linux", target_env = "gnu"),
                all(
                    target_os = "linux",
                    target_env = "musl",
                    target_vendor = "unknown",
                    target_pointer_width = "64",
                    target_endian = "little",
                ),
                target_os = "macos",
            ),
            any(target_arch = "x86_64", target_arch = "aarch64"),
        )),
    ),
    expect(dead_code, reason = "native cache opener unavailable on this target")
)]
impl CacheRead {
    // formal: core — Refuse foreign domains before admitting the bounded cache backing. | rules::owned_payload
    pub(super) fn admit(
        input: &SharedOwned<SecretValue>,
        policy: &IngressOwnershipPolicy,
    ) -> Result<Self, CacheDecodeError> {
        crate::rules::owned_payload(input.shares_custody_domain(policy), input).ok_or(
            AdmissionRefusal::InvalidPlan {
                phase: "native cache read ownership",
            },
        )?;
        let storage = policy.admit(IngressClass::Data, read_plan()?)?;
        Ok(Self {
            bytes: Zeroizing::new(vec![0; READ_BYTES]),
            storage,
            policy: policy.clone(),
        })
    }

    /// Validate the opened object, then read that same descriptor. No path is
    /// reopened and no metadata length is used as an allocation bound.
    // formal: core — Apply the regular-file gate before rewinding and reading the same descriptor. | rules::native_opened_cache
    pub(super) fn read_file(
        self,
        file: &mut File,
    ) -> Result<SharedOwned<SecretValue>, CacheDecodeError> {
        crate::rules::native_opened_cache(file.metadata().ok().map(|metadata| metadata.is_file()))
            .map_err(CacheDecodeError::Account)?;
        file.rewind()
            .map_err(|_| CacheDecodeError::Account(SubscriptionError::Unavailable))?;
        self.read(file)
    }

    // formal: core — Use the exact read step and retain only the original bounded UTF-8 cache. | rules::native_cache_read_step
    fn read(
        mut self,
        reader: &mut impl Read,
    ) -> Result<SharedOwned<SecretValue>, CacheDecodeError> {
        use crate::rules::NativeCacheReadStep;
        let mut used = 0;
        while crate::rules::native_frame_remaining(&self.bytes, used).is_some() {
            let observed = reader
                .read(&mut self.bytes[used..])
                .map_err(|error| error.kind() == std::io::ErrorKind::Interrupted);
            match crate::rules::native_cache_read_step(used, observed, |used, count| used + count) {
                NativeCacheReadStep::Finish => break,
                NativeCacheReadStep::Advance(next) => used = next,
                NativeCacheReadStep::Retry => continue,
                NativeCacheReadStep::Refuse(error) => return Err(CacheDecodeError::Account(error)),
            }
        }
        if !crate::rules::native_cache_length_fits(used) {
            return Err(CacheDecodeError::Account(SubscriptionError::InvalidAccount));
        }
        // Truncation preserves capacity. UTF-8 validation moves the same backing
        // into String; its unused, initially zeroed suffix contains no input.
        self.bytes.truncate(used);
        let bytes = std::mem::take(&mut *self.bytes);
        let text = match crate::rules::native_utf8_result(String::from_utf8(bytes)) {
            Ok(text) => text,
            Err((error, refusal)) => {
                drop(Zeroizing::new(error.into_bytes()));
                return Err(CacheDecodeError::Account(refusal));
            }
        };
        let cache = self.storage.initialize(|| SecretValue::new(text));
        // The original bytes are owned before the existing admitted decoder
        // allocates. Its transient token copies die before the cache escapes.
        drop(SubscriptionTokens::from_native_cache_admitted(
            &cache,
            &self.policy,
        )?);
        Ok(cache)
    }
}

// formal: core — Reserve the bounded cache plus its detection byte and shared owner. | rules::retained_read_bytes
fn read_plan() -> Result<AllocationPlan, AdmissionRefusal> {
    crate::connections::ingress_plan(
        "native original cache read",
        crate::rules::retained_read_bytes(
            MAX_CACHE_BYTES,
            sizing::shared_owner_bytes::<SecretValue>(),
        ),
    )
}

#[cfg(test)]
#[path = "native_codex_ingress_cache_tests.rs"]
mod tests;
