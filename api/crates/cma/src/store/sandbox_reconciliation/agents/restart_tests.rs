//! The answers for a restart that was rolling back when its Sandbox retired.
use super::*;
use crate::store::agent_control_receipt::ControlRequest;
use crate::store::agents::{agent_document, read_agent};
use crate::store::sandbox_maintenance::mongo_integration_tests::{active_sandbox, ready_agent};
use crate::store::sandbox_mongo::record_bson;
use layer2_core::sandbox::store::{AgentControlTarget, AgentStopRequest};
use layer2_core::sandbox::{AgentStopReason, SandboxHome};
use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt};
use mongodb::bson::Bson;

const RECORD: &str = "control_restart_teardown_v1";
const AT: &str = "2026-09-05T00:30:00Z";

/// A Sandbox that retires while the restart of its Agent is rolled back.
struct Case {
    sandbox: Sandbox,
    current: Agent,
    change: SandboxRuntimeLossAgentMutation,
    request: SandboxRuntimeLossRequest,
    row: Document,
}

impl Case {
    fn new(status: AgentStatus) -> Self {
        let mut sandbox = active_sandbox("sbx_retired_restart");
        sandbox.status = SandboxStatus::Retiring;
        sandbox.runtime.as_mut().unwrap().boot_id = Some("b".repeat(32));
        sandbox.lifecycle.home = Some(Box::new(home(&sandbox)));
        let mut current = ready_agent(&sandbox, "agt_retired_restart");
        current.status = status;
        let mut stopped = current.clone();
        stopped.status = AgentStatus::Stopped;
        let request = SandboxRuntimeLossRequest {
            sandbox_id: sandbox.id.clone(),
            expected_revision: sandbox.revision,
            expected_runtime: sandbox.runtime.clone(),
            expected_lease: None,
            retain_runtime: false,
            native_retirement_finality: false,
            interruption_cause: Default::default(),
            observed_at: AT.into(),
        };
        let row = agent_document(&current).unwrap();
        let change = SandboxRuntimeLossAgentMutation {
            expected_revision: current.revision,
            expected_last_seq: current.conversation.last_seq,
            agent: stopped,
            logs: Vec::new(),
        };
        Self {
            sandbox,
            current,
            change,
            request,
            row,
        }
    }

    fn in_phase(mut self, phase: OpExecPhase) -> Self {
        let mut lease = ActiveOpLease::successor(
            None,
            "restart-fixture".into(),
            MajorOpKind::RestartAgent,
            "fixture-member".into(),
            1_000,
        )
        .unwrap();
        lease.phase = phase;
        let stored = mongodb::bson::serialize_to_bson(&lease).unwrap();
        self.row.insert("op_lease", stored);
        self
    }

    /// The record as v0.22.77 to v0.24.351 wrote it.
    fn old_record(&self) -> Bson {
        let request = ControlRequest::Stop(AgentStopRequest {
            target: AgentControlTarget::from(&self.current),
            reason: AgentStopReason::Owner,
            requested_at: AT.into(),
        });
        let revision = i64::try_from(self.current.revision).unwrap();
        Bson::Document(doc! {
            "operation_id": format!("ctl_{}", "c".repeat(32)),
            "request": record_bson(&request).unwrap(),
            "restart_operation_id": "restart-fixture",
            "predecessor": {},
            "revision": revision + 1,
        })
    }

    fn with_record(mut self, record: Bson) -> Self {
        self.row.insert(RECORD, record);
        self
    }

    fn ended_under(
        &self,
        filter: &mut Document,
    ) -> Result<Option<RetiredRestartSettlement>, ApplyError> {
        apply(
            &self.sandbox,
            &self.current,
            &self.change,
            &self.request,
            &self.row,
            filter,
        )
    }

    fn conflicts(&self) -> bool {
        matches!(
            self.ended_under(&mut Document::new()),
            Err(ApplyError::Domain(SandboxStoreError::Conflict))
        )
    }
}

fn home(sandbox: &Sandbox) -> SandboxHome {
    let mut home = SandboxHome::reserve(
        &sandbox.id,
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture-storage".into(),
            capacity_gib: 1,
            template_name: "fixture-seed".into(),
            template_generation: "fixture-generation".into(),
        },
    )
    .unwrap();
    home.bind(HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "fixture-storage".into(),
        storage_generation: "fixture-volume-generation".into(),
    })
    .unwrap();
    home
}

#[test]
fn a_rollback_without_the_old_record_is_a_conflict() {
    // The same restart ends with its Sandbox while it still executes.
    // So only the rollback refuses this fixture.
    let running = Case::new(AgentStatus::Restarting).in_phase(OpExecPhase::Executing);
    let mut filter = Document::new();
    assert!(running.ended_under(&mut filter).unwrap().is_some());
    // And its write requires that the row has no old record.
    assert_eq!(
        filter.get_document(RECORD).unwrap(),
        &doc! { "$exists": false }
    );

    let rolling_back = Case::new(AgentStatus::Restarting).in_phase(OpExecPhase::FencingRollback);
    assert!(applies(
        &rolling_back.sandbox,
        &rolling_back.current,
        &rolling_back.change
    ));
    assert!(rolling_back.conflicts());
}

/// No reader accepts the old step, so no plan is made for this row.
#[test]
fn a_row_of_the_old_shape_cannot_be_read() {
    let old = Case::new(AgentStatus::Starting);
    let record = old.old_record();
    let mut old = old.with_record(record);
    assert!(read_agent(&old.row).is_ok());
    let stored = old.row.get_document_mut("record").unwrap();
    let work = stored.get_document_mut("work").unwrap();
    work.insert("step", "restart_teardown");
    let refused = read_agent(&old.row);
    assert!(
        matches!(&refused, Err(SandboxStoreError::Corrupt(detail)) if detail.contains("step")),
        "{refused:?}"
    );
    // A Starting Agent has no restart to end.
    assert!(!applies(&old.sandbox, &old.current, &old.change));
}

/// No release wrote this pair: the record ended with v0.24.351, this status began with v0.26.0.
#[test]
fn the_old_record_ends_no_restart_of_today() {
    let case = || Case::new(AgentStatus::Restarting).in_phase(OpExecPhase::FencingRollback);
    for record in [Bson::Null, Bson::Document(doc! {}), case().old_record()] {
        let mixed = case().with_record(record);
        assert!(matches!(
            mixed.ended_under(&mut Document::new()),
            Err(ApplyError::Domain(SandboxStoreError::Corrupt(_)))
        ));
    }
}
