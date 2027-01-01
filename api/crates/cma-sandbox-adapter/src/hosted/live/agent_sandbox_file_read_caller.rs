//! Bound file reads to a verified native assignment while the Runtime checks its live home.
use super::*;
use crate::agent_sandbox::native::{NativeHomeRevision, NativeRuntimeProof};
use cma_sandbox_contract::file_read_diagnostics::{measure, measure_by_result, Stage as ReadStage};
use crate::{
    native_file_read_policy::{
        native_file_read_cache_matches, native_file_read_eligible, native_file_read_legacy_refusal,
        native_file_read_receipt_matches,
    },
    relay_readiness_retry_policy::relay_retry_before_deadline,
    runtime_proof_policy::native_status_scope,
};
use tokio::time::{Duration, Instant};

const BINDING_VALIDITY: Duration = Duration::from_millis(crate::owner_protocol::RECEIVER_LEASE_MS);
const DISPATCH_MARGIN: Duration = Duration::from_secs(2);

// formal: blocked — Keep the original file-read dispatch deadline. | Tokio monotonic time | Pass the exact remaining nanoseconds and strict dispatch margin to the checked comparison. | hosted::live::agent_sandbox_backend::file_read::tests::binding_reuse_requires_exact_boot_and_enough_validity_for_dispatch
fn dispatch_deadline(expires: Instant, now: Instant) -> Result<Instant> {
    let remaining = expires.checked_duration_since(now).map(|duration| duration.as_nanos());
    if relay_retry_before_deadline(DISPATCH_MARGIN.as_nanos(), remaining) {
        Ok(expires)
    } else {
        Err(AdapterError::Unavailable(
            "file read binding expired".into(),
        ))
    }
}

#[derive(Default)]
pub(super) struct FileReadBinding {
    verified: Option<VerifiedBinding>,
    legacy_boot: Option<String>,
}

#[derive(Clone)]
struct VerifiedBinding {
    boot: String,
    expires: Instant,
    home_revision: Option<NativeHomeRevision>,
}

impl FileReadBinding {
    // formal: blocked — Reuse only a live proof for the exact requested boot. | Tokio monotonic time and the retained proof | Forward original boot IDs and the remaining nanoseconds without extending expiry. | hosted::live::agent_sandbox_backend::file_read::tests::binding_reuse_requires_exact_boot_and_enough_validity_for_dispatch
    fn current(&self, boot: &str, now: Instant) -> Option<&VerifiedBinding> {
        self.verified.as_ref().filter(|binding| {
            native_file_read_cache_matches(
                &binding.boot,
                boot,
                binding.expires.checked_duration_since(now).map(|duration| duration.as_nanos()),
                DISPATCH_MARGIN.as_nanos(),
            )
        })
    }
}

impl AgentSandboxBackend {
    pub fn with_single_exchange_file_reads(mut self, enabled: bool) -> Self {
        self.single_exchange_file_reads = enabled;
        self
    }

    pub(super) fn assignment_is_current(
        &self,
        handle: &RuntimeHandle,
        assigned: &Arc<binding::Assignment>,
    ) -> bool {
        self.assignments
            .lock()
            .unwrap()
            .get(handle)
            .is_some_and(|current| Arc::ptr_eq(current, assigned))
    }

    pub(super) async fn read_bound_file(
        &self,
        handle: &RuntimeHandle,
        home: &HomeVolumeAttachment,
        request: &AgentFileReadRequest,
    ) -> Result<Option<AgentFileReadReceipt>> {
        if !native_file_read_eligible(self.single_exchange_file_reads, home.request.policy.is_native_vct()) {
            return Ok(None);
        }
        let assigned = self.assignments.lock().unwrap().get(handle).cloned();
        let Some(assigned) = assigned else {
            return Ok(None);
        };
        let identity = crate::hosted::provider_request_identity(&assigned.request)?;
        let home_identity = home.identity()?;
        if !native_status_scope(
            (&request.sandbox_id, request.runtime_generation, &home_identity),
            (
                &identity.sandbox_id,
                identity.generation,
                assigned.request.metadata.get("cma/home-identity").map(String::as_str),
            ),
        ) {
            return Err(binding_changed());
        }
        let started = Instant::now();
        let mut prior = {
            let proof = assigned.file_read.lock().await;
            if proof.legacy_boot.as_ref() == Some(&request.boot_id) {
                return Ok(None);
            }
            proof.current(&request.boot_id, started).cloned()
        };
        let expires = loop {
            let (current, policy) = tokio::join!(
                self.observe_read_binding(
                    handle,
                    home,
                    &assigned,
                    prior
                        .as_ref()
                        .and_then(|binding| binding.home_revision.as_ref()),
                ),
                measure(
                    ReadStage::ReadPolicy,
                    self.client.verify_native_runtime_policy(handle, home),
                ),
            );
            let current = current?;
            self.client
                .complete_native_runtime_policy(home, current.member(), policy)?;
            if let Some(cached) = prior.take().filter(|_| current.home_reused()) {
                if let Ok(expires) = dispatch_deadline(cached.expires, Instant::now()) {
                    break expires;
                }
                // Revalidate the home in full within this read's original budget.
                dispatch_deadline(started + BINDING_VALIDITY, Instant::now())?;
                continue;
            }
            let expires = dispatch_deadline(started + BINDING_VALIDITY, Instant::now())?;
            let mut proof = assigned.file_read.lock().await;
            if proof.legacy_boot.as_ref() == Some(&request.boot_id) {
                return Ok(None);
            }
            // A late observation cannot replace a newer validated proof.
            if proof
                .verified
                .as_ref()
                .is_none_or(|binding| binding.expires <= expires)
            {
                proof.verified = Some(VerifiedBinding {
                    boot: request.boot_id.clone(),
                    expires,
                    home_revision: current.home_revision().cloned(),
                });
            }
            break expires;
        };
        if !self.assignment_is_current(handle, &assigned) {
            return Err(binding_changed());
        }
        let mut checked = request.clone();
        checked.home_identity = Some(home_identity);
        let reply = measure(ReadStage::RuntimeRead, async {
            let expires = dispatch_deadline(expires, Instant::now())?;
            tokio::time::timeout_at(
                expires,
                self.transport.exchange_bound_file_read(
                    handle,
                    &assigned.pod,
                    &assigned.request_sha256,
                    checked,
                ),
            )
            .await
            .map_err(|_| AdapterError::Unavailable("file read binding expired".into()))?
        })
        .await;
        if !self.assignment_is_current(handle, &assigned) {
            return Err(binding_changed());
        }
        let reply = match reply {
            Ok(Some(reply)) => reply,
            Ok(None) => return Ok(None),
            Err(error) => {
                assigned.file_read.lock().await.verified = None;
                return Err(error);
            }
        };
        match reply {
            ResponseFrame::ReadAgentFile(receipt) => {
                measure(ReadStage::ReceiptValidation, async {
                    if !native_file_read_receipt_matches(
                        (&receipt.path, receipt.size_bytes),
                        (&request.path, request.max_bytes),
                    ) {
                        return Err(AdapterError::unexpected_reply("file read"));
                    }
                    receipt.content()?;
                    Ok(Some(receipt))
                })
                .await
            }
            ResponseFrame::Failure(failure)
                if failure.operation == wire::WireOperation::ReadAgentFile =>
            {
                // A pre-extension Runtime rejects the extra field before dispatch.
                // Never repeat a sent read after a transport or authority failure.
                if native_file_read_legacy_refusal(failure.retryable, &failure.code, &failure.detail) {
                    let mut proof = assigned.file_read.lock().await;
                    proof.legacy_boot = Some(request.boot_id.clone());
                    proof.verified = None;
                    return Ok(None);
                }
                assigned.file_read.lock().await.verified = None;
                Err(crate::hosted::live::reply::failure_error(failure))
            }
            _ => Err(AdapterError::unexpected_reply("file read")),
        }
    }

    async fn observe_read_binding(
        &self,
        handle: &RuntimeHandle,
        home: &HomeVolumeAttachment,
        assigned: &binding::Assignment,
        prior: Option<&NativeHomeRevision>,
    ) -> Result<NativeRuntimeProof> {
        measure_by_result(
            ReadStage::ReadBinding,
            async {
                let current = self
                    .client
                    .native_runtime_proof_with_revision(handle, &assigned.request, home, prior)
                    .await?;
                if current.pod() != &assigned.pod || !current.matches(&assigned.request, home)? {
                    return Err(binding_changed());
                }
                Ok(current)
            },
            |current| {
                if current.home_reused() {
                    ReadStage::ReadBindingReused
                } else {
                    ReadStage::ReadBinding
                }
            },
        )
        .await
    }
}

fn binding_changed() -> AdapterError {
    AdapterError::Rejected("runtime file read binding changed".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binding_reuse_requires_exact_boot_and_enough_validity_for_dispatch() {
        let now = Instant::now();
        let expires = now + BINDING_VALIDITY;
        let proof = FileReadBinding {
            verified: Some(VerifiedBinding {
                boot: "boot".into(),
                expires,
                home_revision: None,
            }),
            legacy_boot: None,
        };
        assert_eq!(proof.current("boot", now).unwrap().expires, expires);
        assert!(proof.current("replacement", now).is_none());
        let cutoff = expires - DISPATCH_MARGIN;
        let tick = Duration::from_nanos(1);
        assert!(proof.current("boot", cutoff).is_none());
        assert_eq!(dispatch_deadline(expires, cutoff - tick).unwrap(), expires);
        for now in [cutoff, cutoff + tick, expires + tick] {
            assert!(matches!(
                dispatch_deadline(expires, now),
                Err(AdapterError::Unavailable(detail)) if detail == "file read binding expired"
            ));
        }
    }
}
