//! Read-only runtime ledger counters on the contract-4 status surface.
use crate::{
    runtime_ledger_maintenance::valid_sha256, AdapterError, Result, RuntimeStatus,
    RuntimeStatusRequest,
};
use serde::{Deserialize, Serialize};

pub const RUNTIME_LEDGER_STATUS_MEDIA_TYPE: &str =
    "application/vnd.cma.runtime-ledger-status.v4+json";

const MAX_OBSERVATION_BYTES: usize = 32 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum LedgerStatusContract {
    #[serde(rename = "4")]
    Current,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeLedgerObservation {
    runtime_contract: LedgerStatusContract,
    pub runtime: RuntimeStatus,
    pub ledger: RuntimeLedgerStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "format", rename_all = "snake_case", deny_unknown_fields)]
pub enum RuntimeLedgerStatus {
    /// Observation leaves a historical store untouched. Its counts are unknown.
    LegacyMigrationRequired,
    Indexed {
        counters: RuntimeLedgerCounters,
    },
}

/// Count retained receipts and unresolved operations across the same durable
/// scope set and SQLite snapshot. Authority and logical processes are counted
/// independently. Zero unresolved work cannot establish physical quiescence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeLedgerCounters {
    pub store_id: String,
    pub revision: u64,
    pub receipt_scopes: u64,
    pub operations: u64,
    pub terminal: u64,
    pub max_terminal_per_scope: u64,
    pub admitted: u64,
    pub started: u64,
    pub indeterminate: u64,
    pub authority: u64,
    pub logical_processes: u64,
    pub allocated_bytes: u64,
    pub maximum_bytes: u64,
}

impl RuntimeLedgerCounters {
    pub const TERMINAL_RETENTION_PER_SCOPE: u64 = 256;

    fn validate(&self) -> Result<()> {
        let operation_total = self
            .terminal
            .checked_add(self.admitted)
            .and_then(|total| total.checked_add(self.started))
            .and_then(|total| total.checked_add(self.indeterminate));
        let valid_store = uuid::Uuid::parse_str(&self.store_id)
            .is_ok_and(|id| !id.is_nil() && id.to_string() == self.store_id);
        if !valid_store
            || operation_total != Some(self.operations)
            || (self.receipt_scopes == 0) != (self.operations == 0)
            || self.receipt_scopes > self.operations
            || (self.max_terminal_per_scope == 0) != (self.terminal == 0)
            || self.max_terminal_per_scope > self.terminal
            || self.max_terminal_per_scope > Self::TERMINAL_RETENTION_PER_SCOPE
            || self.max_terminal_per_scope
                > self
                    .operations
                    .saturating_sub(self.receipt_scopes.saturating_sub(1))
            || self.terminal
                > self
                    .receipt_scopes
                    .saturating_mul(self.max_terminal_per_scope)
            || self.maximum_bytes == 0
            || self.allocated_bytes > self.maximum_bytes
        {
            return Err(invalid());
        }
        Ok(())
    }
}

impl RuntimeLedgerObservation {
    pub fn new(runtime: RuntimeStatus, ledger: RuntimeLedgerStatus) -> Self {
        Self {
            runtime_contract: LedgerStatusContract::Current,
            runtime,
            ledger,
        }
    }

    pub fn validate_for(&self, request: &RuntimeStatusRequest) -> Result<()> {
        self.runtime.validate_for(request)?;
        if let RuntimeLedgerStatus::Indexed { counters } = &self.ledger {
            counters.validate()?;
        }
        Ok(())
    }

    /// Verify readback against the independently recorded runtime boot.
    pub fn validate_for_boot(&self, request: &RuntimeStatusRequest, boot_id: &str) -> Result<()> {
        self.validate_for(request)?;
        if self.runtime.boot_id != boot_id {
            return Err(invalid());
        }
        Ok(())
    }

    /// Correlate an attached receipt with the original serialized U2 key.
    /// The caller supplies the recorded key and checks the receipt's scope and
    /// authority independently. Readback never derives a key or grants authority.
    pub fn validate_operation_evidence(
        &self,
        request: &RuntimeStatusRequest,
        boot_id: &str,
        recorded_rt_op_id: &str,
        observed_rt_op_id: &str,
    ) -> Result<()> {
        self.validate_for_boot(request, boot_id)?;
        if !valid_sha256(recorded_rt_op_id) || observed_rt_op_id != recorded_rt_op_id {
            return Err(invalid());
        }
        Ok(())
    }

    pub fn decode(bytes: &[u8], request: &RuntimeStatusRequest) -> Result<Self> {
        if bytes.len() > MAX_OBSERVATION_BYTES {
            return Err(invalid());
        }
        let observation: Self = serde_json::from_slice(bytes).map_err(|_| invalid())?;
        observation.validate_for(request)?;
        Ok(observation)
    }
}

fn invalid() -> AdapterError {
    AdapterError::Rejected("runtime ledger observation is invalid".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::v4::{OpenAgentCompleteResponse, PurgeAgentSlotResponse};
    use serde_json::json;

    fn request() -> RuntimeStatusRequest {
        RuntimeStatusRequest {
            sandbox_id: "test".into(),
            generation: 1,
            home_identity: "a".repeat(43),
        }
    }

    fn runtime() -> RuntimeStatus {
        serde_json::from_value(json!({
            "sandbox_id": "test", "generation": 1, "home_identity": "a".repeat(43),
            "boot_id": "b".repeat(32), "installation_ready": true, "credential_ready": false,
            "restore_pending": false, "agent_processes": 0
        }))
        .unwrap()
    }

    fn counters() -> RuntimeLedgerCounters {
        RuntimeLedgerCounters {
            store_id: uuid::Uuid::from_u128(1).to_string(),
            revision: 2_000,
            receipt_scopes: 2,
            operations: 1_286,
            terminal: 259,
            max_terminal_per_scope: 256,
            admitted: 1_025,
            started: 1,
            indeterminate: 1,
            authority: 3,
            logical_processes: 2,
            allocated_bytes: 4_096,
            maximum_bytes: 65_536,
        }
    }

    #[test]
    fn explicit_unavailable_counts_and_unsupported_status_are_distinct() {
        let observation =
            RuntimeLedgerObservation::new(runtime(), RuntimeLedgerStatus::LegacyMigrationRequired);
        let bytes = serde_json::to_vec(&observation).unwrap();
        assert_eq!(
            RuntimeLedgerObservation::decode(&bytes, &request()).unwrap(),
            observation
        );
        let mut wrong = request();
        wrong.generation = 2;
        assert!(RuntimeLedgerObservation::decode(&bytes, &wrong).is_err());
        assert!(RuntimeLedgerObservation::decode(b"{}", &request()).is_err());

        let mut previous = serde_json::to_value(&observation).unwrap();
        previous.as_object_mut().unwrap().remove("runtime_contract");
        for unsupported in [
            previous,
            json!({"runtime": runtime(), "runtime_contract": "3", "ledger": observation.ledger}),
            json!({"RuntimeStatus": runtime()}),
            serde_json::to_value(runtime()).unwrap(),
        ] {
            let bytes = serde_json::to_vec(&unsupported).unwrap();
            assert!(RuntimeLedgerObservation::decode(&bytes, &request()).is_err());
        }
    }

    #[test]
    fn v4_ledger_status_reports_retention_and_unresolved_work() {
        let counters = counters();
        let observation = RuntimeLedgerObservation::new(
            runtime(),
            RuntimeLedgerStatus::Indexed {
                counters: counters.clone(),
            },
        );
        let bytes = serde_json::to_vec(&observation).unwrap();
        let decoded = RuntimeLedgerObservation::decode(&bytes, &request()).unwrap();
        assert_eq!(decoded, observation);
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["runtime_contract"], "4");
        assert_eq!(value["ledger"]["counters"]["receipt_scopes"], 2);
        assert_eq!(value["ledger"]["counters"]["terminal"], 259);
        assert_eq!(value["ledger"]["counters"]["max_terminal_per_scope"], 256);
        assert_eq!(value["ledger"]["counters"]["admitted"], 1_025);
        assert_eq!(value["ledger"]["counters"]["started"], 1);
        assert_eq!(value["ledger"]["counters"]["indeterminate"], 1);
        assert_eq!(value["ledger"]["counters"]["authority"], 3);
        assert_eq!(value["ledger"]["counters"]["logical_processes"], 2);
        let boot = observation.runtime.boot_id.as_str();
        assert!(decoded.validate_for_boot(&request(), boot).is_ok());
        assert!(decoded
            .validate_for_boot(&request(), &"c".repeat(32))
            .is_err());
        let mut other_lineage = request();
        other_lineage.home_identity = "d".repeat(43);
        assert!(decoded.validate_for_boot(&other_lineage, boot).is_err());

        // Captured U2 supervisor keys for the synthetic operation and actions
        // in the receipts. Takeover can change the acknowledged fence.
        let original_open = "f6d9f13fb923bb3c5e39de9cf81bc14b00fc76af85d58c9951cd2c625effbbe6";
        let original_purge = "6e1fc6bc74de6aeec67765e93798dfed0873933e6e54d7471acba2996d890b1d";
        let open: OpenAgentCompleteResponse = serde_json::from_value(json!({
            "authority_fence": 11,
            "receipt": {
                "rt_op_id": original_open,
                "resources": {
                    "agent_id": "fixture-agent", "worktree_path": "/fixture/tree",
                    "branch": "fixture", "base_commit": "a".repeat(40), "home": "/fixture/home"
                },
                "conversation_id": "fixture-conversation"
            }
        }))
        .unwrap();
        let purge: PurgeAgentSlotResponse = serde_json::from_value(json!({
            "authority_fence": 12,
            "receipt": { "rt_op_id": original_purge, "slot": "fixture-agent" }
        }))
        .unwrap();
        for (recorded, observed) in [
            (original_open, open.receipt.rt_op_id.as_str()),
            (original_purge, purge.receipt.rt_op_id.as_str()),
        ] {
            assert!(decoded
                .validate_operation_evidence(&request(), boot, recorded, observed)
                .is_ok());
        }
        assert!(decoded
            .validate_operation_evidence(&request(), boot, original_open, &purge.receipt.rt_op_id)
            .is_err());
        assert!(decoded
            .validate_operation_evidence(&request(), boot, "not-a-key", "not-a-key")
            .is_err());
    }

    #[test]
    fn indexed_counts_are_bounded_and_identity_checked() {
        let valid = counters();
        for (field, invalid_value) in [
            ("terminal", json!(valid.operations + 1)),
            ("operations", json!(u64::MAX)),
            ("admitted", json!(u64::MAX)),
            ("max_terminal_per_scope", json!(257)),
            ("receipt_scopes", json!(1)),
            ("store_id", json!("")),
            ("allocated_bytes", json!(valid.maximum_bytes + 1)),
            ("maximum_bytes", json!(0)),
        ] {
            let mut value = serde_json::to_value(&valid).unwrap();
            value[field] = invalid_value;
            let counters = serde_json::from_value(value).unwrap();
            let observation =
                RuntimeLedgerObservation::new(runtime(), RuntimeLedgerStatus::Indexed { counters });
            assert!(
                observation.validate_for(&request()).is_err(),
                "field {field}"
            );
            let bytes = serde_json::to_vec(&observation).unwrap();
            assert!(
                RuntimeLedgerObservation::decode(&bytes, &request()).is_err(),
                "field {field}"
            );
        }
        assert!(RuntimeLedgerObservation::decode(
            &vec![b' '; MAX_OBSERVATION_BYTES + 1],
            &request()
        )
        .is_err());
    }
}
