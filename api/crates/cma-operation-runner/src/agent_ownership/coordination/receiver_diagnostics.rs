use super::{Authority, OwnershipError, OwnershipToken, Settlement};
use crate::agent_ownership::{
    effect_owner_rules::owner_covers,
    local_custody_rules::{cleanup_is_quarantined, sole_receiver},
    maintenance_rules::error_reason,
};
use cma_types::AgentId;
use cma_sandbox_adapter::owner_protocol::{
    OwnershipFailure, OwnershipFailureReason, ReceiverSettlementFailure,
};
use sha2::{Digest, Sha256};
use std::{cell::Cell, future::Future};

pub const TARGET: &str = "receiver_ownership";

tokio::task_local! {
    static ACQUISITION_REFUSAL: Cell<Option<&'static str>>;
}

// formal: no decision — Keep the refusal for the task that asked.
pub(super) fn acquisition_refused(reason: &'static str) {
    let _ = ACQUISITION_REFUSAL.try_with(|refusal| refusal.set(Some(reason)));
}

// formal: no decision — Run the acquisition in its own scope and return the refusal that it kept.
pub async fn capture_acquisition_refusal<T>(
    acquire: impl Future<Output = T>,
) -> (T, Option<&'static str>) {
    ACQUISITION_REFUSAL
        .scope(Cell::new(None), async {
            let result = acquire.await;
            (result, ACQUISITION_REFUSAL.with(Cell::get))
        })
        .await
}

// formal: blocked — Record a refused acquisition and return its result unchanged. | tracing | The record carries digests and fixed names, never raw identities or messages. | challenge_apply_and_peer_refusal_share_redacted_owner_lineage
pub(super) async fn trace_acquisition<T>(
    token: &OwnershipToken,
    request_sha256: &str,
    acquire: impl Future<Output = T>,
) -> T {
    let (result, refusal) = capture_acquisition_refusal(acquire).await;
    if let Some(reason) = refusal {
        let fields = Correlation::new(&token.agent_id, None, &token.instance_id);
        with_root(|| {
            tracing::info!(target: TARGET, parent: None,
                agent_sha256 = %fields.agent_sha256, instance_sha256 = %fields.instance_sha256,
                epoch = token.epoch, protocol = token.protocol, request_sha256,
                stage = "peer_live_local_acquire", reason,
                "Agent peer live local authority acquisition refused");
        });
    }
    result
}

// formal: blocked — Record whether the lease of a challenge was applied. | tracing | The record carries digests and fixed names, never raw identities or messages. | challenge_apply_and_peer_refusal_share_redacted_owner_lineage
pub(super) fn challenge_lease_applied(token: &OwnershipToken, applied: bool) {
    let fields = Correlation::new(&token.agent_id, None, &token.instance_id);
    with_root(|| {
        tracing::info!(target: TARGET, parent: None,
            agent_sha256 = %fields.agent_sha256, instance_sha256 = %fields.instance_sha256,
            epoch = token.epoch, protocol = token.protocol, stage = "challenge_lease_local_apply",
            outcome = if applied { "applied" } else { "rejected" },
            "Agent receiver challenge lease local apply finished");
    });
}

pub(super) enum Event {
    First(OwnershipFailure),
    Operation {
        stage: &'static str,
        reason: OwnershipFailureReason,
    },
    Recorded,
    Unconfirmed(OwnershipFailureReason),
}

// formal: no decision — Hash the value and format it as hexadecimal text.
fn digest(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

/// Retain lineage from an existing Agent read under its exact execution authority.
// formal: core — Keep the Sandbox only on the running authority of exactly that Agent. | agent_ownership::effect_owner_rules::owner_covers
pub fn observe_agent_sandbox(agent: &AgentId, sandbox: &cma_types::SandboxId) {
    let authority = super::execution_authority();
    let owned = authority.as_ref().map(|own| own.token.agent_id.as_str());
    if owner_covers(owned, agent.as_str()) {
        if let Some(authority) = &authority {
            authority.observe_diagnostic_sandbox(sandbox.as_str());
        }
    }
}

pub struct Correlation {
    pub agent_sha256: String,
    pub sandbox_sha256: Option<String>,
    pub instance_sha256: String,
    pub receiver_sha256: Option<String>,
    pub epoch: Option<u64>,
}

impl Correlation {
    // formal: no decision — Hash the given identities.
    pub fn new(agent: &AgentId, sandbox: Option<&str>, instance: &str) -> Self {
        Self {
            agent_sha256: digest(agent.as_str()),
            sandbox_sha256: sandbox.map(digest),
            instance_sha256: digest(instance),
            receiver_sha256: None,
            epoch: None,
        }
    }
}

impl Authority {
    /// Retain only hashed diagnostic lineage on this exact owner incarnation.
    // formal: no decision — Keep the digest of the first Sandbox.
    pub fn observe_diagnostic_sandbox(&self, sandbox_id: &str) {
        self.sandbox_sha256.get_or_init(|| digest(sandbox_id));
    }

    // formal: core — Read the registered receivers under their lock and name the only one. | agent_ownership::local_custody_rules::sole_receiver
    pub fn receiver_correlation(&self) -> Correlation {
        let receivers = self.receivers.lock().unwrap();
        let mut identities = receivers.keys();
        let first = identities.next();
        let more = identities.next().is_some();
        let identity = sole_receiver(first, more);
        self.correlation_for_receiver(identity.map(String::as_str))
    }

    // formal: no decision — Hash the identities of this owner and the given receiver.
    fn correlation_for_receiver(&self, receiver: Option<&str>) -> Correlation {
        let mut fields = Correlation::new(&self.token.agent_id, None, &self.token.instance_id);
        fields.sandbox_sha256 = self.sandbox_sha256.get().cloned();
        fields.receiver_sha256 = receiver.map(digest);
        fields.epoch = Some(self.token.epoch);
        fields
    }

    // formal: blocked — Record a failed handoff with the class of its error. | tracing | The record carries digests and fixed names, never raw identities or messages. | handoff_and_settlement_failures_carry_only_digests_and_names
    pub fn log_receiver_handoff_failure(
        &self,
        stage: &'static str,
        error: &OwnershipError,
        message: &'static str,
    ) {
        let fields = self.receiver_correlation();
        with_root(|| {
            tracing::warn!(target: TARGET, parent: None,
            agent_sha256 = %fields.agent_sha256, sandbox_sha256 = fields.sandbox_sha256.as_deref(),
            instance_sha256 = %fields.instance_sha256, receiver_sha256 = fields.receiver_sha256.as_deref(),
            epoch = self.token.epoch, stage, reason = super::transport::failure_reason(error).as_str(),
            message)
        });
    }

    // formal: blocked — Record an unconfirmed revocation with the class of its error. | tracing | The record carries digests and fixed names, never raw identities or messages. | typed_cleanup_failure_keeps_its_class_and_hashed_receiver_lineage
    pub(super) fn log_receiver_cleanup_failure(
        &self,
        receiver: &str,
        after_local_drain: bool,
        error: &OwnershipError,
    ) {
        let fields = self.correlation_for_receiver(Some(receiver));
        with_root(|| {
            tracing::warn!(target: TARGET, parent: None,
            agent_sha256 = %fields.agent_sha256, sandbox_sha256 = fields.sandbox_sha256.as_deref(),
            instance_sha256 = %fields.instance_sha256, receiver_sha256 = fields.receiver_sha256.as_deref(),
            epoch = self.token.epoch, stage = "receiver_revocation", after_local_drain,
            reason = super::transport::failure_reason(error).as_str(),
            "Receiver revocation could not be confirmed")
        });
    }

    // formal: blocked — Record one fixed name for each proof of a stopped receiver, and nothing without a receiver. | tracing | The record carries digests and fixed names, never raw identities or messages. | containment_events_distinguish_proofs_and_exclude_raw_identity_error_and_parent_fields
    pub(super) fn log_receiver_cleanup(
        &self,
        receiver: &str,
        after_local_drain: bool,
        cleanup: cma_sandbox_adapter::owner_protocol::ReceiverCleanup,
    ) {
        use cma_sandbox_adapter::owner_protocol::ReceiverCleanup;
        let (outcome, message) = match cleanup {
            ReceiverCleanup::Acknowledged => ("acknowledged", "Receiver revocation acknowledged"),
            ReceiverCleanup::StoppedAfterPause => (
                "stopped_after_pause",
                "Receiver stopped after committed Pause",
            ),
            ReceiverCleanup::StoppedBeforeRevive => (
                "stopped_before_revive",
                "Receiver from the boot replaced by committed Revive is absent",
            ),
            ReceiverCleanup::StoppedBeforeImageUpdate => (
                "stopped_before_image_update",
                "Receiver from the boot replaced by committed Image Update is absent",
            ),
            ReceiverCleanup::StoppedAfterRetirement => (
                "stopped_after_retirement",
                "Receiver stopped after committed Retirement",
            ),
            ReceiverCleanup::NoReceiver => return,
        };
        let fields = self.correlation_for_receiver(Some(receiver));
        with_root(|| {
            tracing::info!(target: TARGET, parent: None,
                agent_sha256 = %fields.agent_sha256, sandbox_sha256 = fields.sandbox_sha256.as_deref(),
                instance_sha256 = %fields.instance_sha256, receiver_sha256 = fields.receiver_sha256.as_deref(),
                epoch = self.token.epoch, stage = "receiver_revocation", after_local_drain,
                outcome, "{}", message);
        });
    }

    // formal: blocked — Record the settlement under its fixed name. | tracing | The record carries digests and fixed names, never raw identities or messages. | first_retirement_source_survives_late_failures_and_repeated_cleanup
    pub(super) fn log_ownership_cleanup_completed(&self, settlement: Settlement) {
        let fields = self.receiver_correlation();
        with_root(|| {
            tracing::info!(target: TARGET, parent: None,
                agent_sha256 = %fields.agent_sha256, sandbox_sha256 = fields.sandbox_sha256.as_deref(),
                instance_sha256 = %fields.instance_sha256, receiver_sha256 = fields.receiver_sha256.as_deref(),
                epoch = self.token.epoch, stage = "receiver_housekeeping",
                first_retirement_source = self.first_retirement_source(),
                outcome = match settlement {
                    Settlement::Released => "released",
                    Settlement::Superseded { .. } => "superseded",
                },
                "Ownership cleanup completed");
        });
    }

    // formal: core — Record why an authority is retained and whether it is quarantined. | tracing | The record carries digests and fixed names, never raw identities or messages. | agent_ownership::local_custody_rules::cleanup_is_quarantined
    pub fn log_retirement_pending(&self, error: &OwnershipError) {
        let failure = self.receiver_settlement_failure();
        let fields = failure.as_ref().map_or_else(
            || self.receiver_correlation(),
            |(identity, _)| self.correlation_for_receiver(Some(identity)),
        );
        let outcome = if cleanup_is_quarantined(failure.is_some(), error) {
            "quarantined"
        } else {
            "pending"
        };
        let reason = failure.as_ref().map_or_else(
            || super::transport::failure_reason(error).as_str(),
            |(_, failure)| failure.as_str(),
        );
        let error_kind = error_reason(error);
        with_root(|| {
            tracing::warn!(target: TARGET, parent: None,
                agent_sha256 = %fields.agent_sha256, sandbox_sha256 = fields.sandbox_sha256.as_deref(),
                instance_sha256 = %fields.instance_sha256, receiver_sha256 = fields.receiver_sha256.as_deref(),
                epoch = self.token.epoch, stage = "receiver_housekeeping", outcome, reason, error_kind,
                "Ownership cleanup retains fenced authority");
        });
    }

    // formal: blocked — Record the typed failure of one settlement attempt. | tracing | The record carries digests and fixed names, never raw identities or messages. | handoff_and_settlement_failures_carry_only_digests_and_names
    pub(super) fn log_receiver_settlement_failure(
        &self,
        receiver: &str,
        failure: OwnershipFailure,
        kind: ReceiverSettlementFailure,
    ) {
        let fields = self.correlation_for_receiver(Some(receiver));
        with_root(|| {
            tracing::warn!(target: TARGET, parent: None,
                agent_sha256 = %fields.agent_sha256, sandbox_sha256 = fields.sandbox_sha256.as_deref(),
                instance_sha256 = %fields.instance_sha256, receiver_sha256 = fields.receiver_sha256.as_deref(),
                epoch = self.token.epoch, phase = failure.phase.as_str(), reason = failure.reason.as_str(),
                settlement_failure = kind.as_str(), http_status = failure.http_status,
                "Receiver settlement attempt failed");
        });
    }
}

// formal: blocked — Run the record under a root span without fields, unless a filter disables that span. | tracing | The filter decides whether the span is enabled. | safe_diagnostic_events_exclude_ancestors_in_text_json_and_selective_filters
pub fn with_root(emit: impl FnOnce()) {
    // JSON formatters include the current span even on parent:none events.
    // Suppress output if a selective filter disables this field-free root.
    let root = tracing::error_span!(target: TARGET, parent: None, "receiver_ownership");
    if root.is_disabled() {
        return;
    }
    let _entered = root.enter();
    emit();
}

// formal: blocked — Record one negotiation event under its fixed message. | tracing | The record carries digests and fixed names, never raw identities or messages. | safe_diagnostic_events_exclude_ancestors_in_text_json_and_selective_filters
pub(super) fn emit(token: &OwnershipToken, fields: &Correlation, event: Event) {
    let agent_sha256 = &fields.agent_sha256;
    let instance_sha256 = &fields.instance_sha256;
    let sandbox_sha256 = fields.sandbox_sha256.as_deref();
    let receiver_sha256 = fields.receiver_sha256.as_deref();
    let epoch = token.epoch;
    with_root(|| match event {
        Event::First(failure) => tracing::warn!(target: TARGET, parent: None,
            %agent_sha256, %instance_sha256, sandbox_sha256, receiver_sha256, epoch,
            phase = failure.phase.as_str(), reason = failure.reason.as_str(),
            http_status = failure.http_status, protocol = failure.protocol, lease_ms = failure.lease_ms,
            "Receiver ownership negotiation failed"),
        Event::Operation { stage, reason } => {
            tracing::warn!(target: TARGET, parent: None,
            %agent_sha256, %instance_sha256, sandbox_sha256, receiver_sha256, epoch, stage, reason = reason.as_str(),
            "Receiver ownership operation failed")
        }
        Event::Recorded => tracing::info!(target: TARGET, parent: None,
            %agent_sha256, %instance_sha256, sandbox_sha256, receiver_sha256, epoch, "Receiver ownership failure durably recorded"),
        Event::Unconfirmed(reason) => tracing::warn!(target: TARGET, parent: None,
            %agent_sha256, %instance_sha256, sandbox_sha256, receiver_sha256, epoch, reason = reason.as_str(),
            "Receiver ownership failure persistence unconfirmed"),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_ownership::coordination::{
        test_support::MemoryOwnershipStore, MaintenancePolicy,
    };
    use cma_sandbox_adapter::owner_protocol::OwnershipPhase;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Output(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Output {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[tokio::test(start_paused = true)]
    async fn handoff_and_settlement_failures_carry_only_digests_and_names() {
        use cma_sandbox_adapter::owner_protocol::TransportAuthority;
        // Keep another thread's unobserved first event from disabling this one.
        let _other = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
        let owner = Authority::with_store_policy(
            OwnershipToken {
                agent_id: AgentId("raw-agent".into()),
                instance_id: "raw-member".into(),
                epoch: 3,
                protocol: 1,
            },
            tokio::time::Instant::now() + std::time::Duration::from_secs(15),
            MemoryOwnershipStore::default().client(),
            MaintenancePolicy::ContainFailures,
            None,
        );
        let output = Output::default();
        let writer = output.clone();
        let subscriber = tracing_subscriber::fmt()
            .json()
            .without_time()
            .with_writer(move || writer.clone())
            .finish();
        let _subscriber = tracing::subscriber::set_default(subscriber);
        let error = OwnershipError::Invalid("raw-detail".into());
        owner.log_receiver_handoff_failure("receiver_handoff", &error, "Receiver handoff failed");
        owner.observe_settlement_failure(
            "raw-receiver",
            OwnershipFailure::new(OwnershipPhase::Renew, OwnershipFailureReason::Deadline),
            ReceiverSettlementFailure::Invalid,
        );
        let text = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
        assert!(!text.contains("raw-"), "{text}");
        let events: Vec<serde_json::Value> = text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(events.len(), 2, "{text}");
        let (handoff, settlement) = (&events[0]["fields"], &events[1]["fields"]);
        assert_eq!(handoff["stage"], "receiver_handoff");
        assert_eq!(handoff["reason"], "authority_lost");
        assert_eq!(settlement["phase"], OwnershipPhase::Renew.as_str());
        assert_eq!(settlement["reason"], "deadline");
        assert_eq!(
            settlement["settlement_failure"],
            ReceiverSettlementFailure::Invalid.as_str()
        );
        assert_eq!(settlement["receiver_sha256"], digest("raw-receiver"));
        for fields in [handoff, settlement] {
            assert_eq!(fields["agent_sha256"], digest("raw-agent"));
            assert_eq!(fields["instance_sha256"], digest("raw-member"));
            assert_eq!(fields["epoch"], 3);
        }
    }
}
