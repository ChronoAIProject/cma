use cma_core_store::command_lane::{
    diagnose_invalid_counters as invalid_counters, fields, read, require_destructive_settlement,
};
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::agent_io::{CommandClaim, CommandLane, CommandLease, CommandLedgerError};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::AgentId;
use mongodb::bson::{doc, serialize_to_bson, serialize_to_document, Bson, Document};

const AGENT: &str = "agt_lane_fixture";
const VERSION: i64 = 1;

fn row() -> Document {
    doc! {"_id": AGENT, "document_schema_version": VERSION, "last_order": 3_i64}
}

#[test]
fn lane_counters_preserve_missing_fence_default_and_diagnostic_kind() {
    assert!(!invalid_counters(&row()));
    assert_eq!(read(&row(), AGENT, VERSION).unwrap().next_fence, 1);
    for value in [Bson::Int64(0), Bson::Int64(-1)] {
        let mut document = row();
        document.insert("next_fence", value);
        assert!(invalid_counters(&document));
        assert!(matches!(
            read(&document, AGENT, VERSION),
            Err(CommandLedgerError::Corrupt)
        ));
    }
    for value in [Bson::Null, Bson::Int32(1)] {
        let mut document = row();
        document.insert("next_fence", value);
        assert!(!invalid_counters(&document));
        assert!(matches!(
            read(&document, AGENT, VERSION),
            Err(CommandLedgerError::Corrupt)
        ));
    }
}

#[test]
fn lane_requires_the_exact_identity_and_schema() {
    assert!(matches!(
        read(&row(), "agt_other", VERSION),
        Err(CommandLedgerError::Corrupt)
    ));
    assert!(matches!(
        read(&row(), AGENT, VERSION + 1),
        Err(CommandLedgerError::Corrupt)
    ));
    let mut document = row();
    document.insert("document_schema_version", 1_i32);
    assert_eq!(read(&document, AGENT, VERSION).unwrap().last_order, 3);
}

#[test]
fn lane_write_preserves_signed_keys_and_refuses_out_of_range_counts() {
    let lane = CommandLane {
        last_order: 4,
        next_fence: 7,
        lease: None,
    };
    assert_eq!(
        fields(&lane, VERSION).unwrap(),
        doc! {"document_schema_version": 1_i64, "last_order": 4_i64, "next_fence": 7_i64, "lease": Bson::Null}
    );
    let overflow = CommandLane {
        next_fence: u64::MAX,
        ..lane
    };
    assert!(matches!(
        fields(&overflow, VERSION),
        Err(CommandLedgerError::Corrupt)
    ));
}

#[test]
fn lease_requires_the_lane_agent_a_prior_fence_and_valid_expiry() {
    let mut document = row();
    document.insert("next_fence", 7_i64);
    let mut lease = CommandLease {
        claim: CommandClaim {
            agent_id: AgentId(AGENT.into()),
            command_id: AgentCommandId("cmd_lane_fixture".into()),
            holder: "member-fixture".into(),
            fence: 6,
        },
        expires_at: "2026-09-01T00:00:00Z".into(),
    };
    document.insert("lease", serialize_to_bson(&lease).unwrap());
    assert_eq!(
        read(&document, AGENT, VERSION).unwrap().lease,
        Some(lease.clone())
    );
    for (agent, fence, expiry) in [
        ("agt_other", 6, "2026-09-01T00:00:00Z"),
        (AGENT, 0, "2026-09-01T00:00:00Z"),
        (AGENT, 7, "2026-09-01T00:00:00Z"),
        (AGENT, 6, "invalid"),
    ] {
        lease.claim.agent_id = AgentId(agent.into());
        lease.claim.fence = fence;
        lease.expires_at = expiry.into();
        document.insert("lease", serialize_to_bson(&lease).unwrap());
        assert!(matches!(
            read(&document, AGENT, VERSION),
            Err(CommandLedgerError::Corrupt)
        ));
    }
}

#[test]
fn destructive_settlement_requires_matching_authority_and_preserves_refusals() {
    for (kind, status) in [
        (MajorOpKind::StopAgent, "stopping"),
        (MajorOpKind::StopAgent, "stopped"),
        (MajorOpKind::DeleteAgent, "deleting"),
        (MajorOpKind::RemoveWorkspace, "deleted"),
        (MajorOpKind::RetireSandbox, "deleted"),
    ] {
        let lease =
            ActiveOpLease::successor(None, "op_current".into(), kind, "member".into(), 10).unwrap();
        let row = doc! {"op_lease": serialize_to_document(&lease).unwrap(), "status": status};
        assert!(require_destructive_settlement(&row, "op_current").is_ok());
        assert!(matches!(
            require_destructive_settlement(&row, "op_other"),
            Err(CommandLedgerError::StaleClaim)
        ));
    }

    let stop = ActiveOpLease::successor(
        None,
        "op_current".into(),
        MajorOpKind::StopAgent,
        "member".into(),
        10,
    )
    .unwrap();
    let mut row = doc! {"op_lease": serialize_to_document(&stop).unwrap(), "status": "deleting"};
    assert!(matches!(
        require_destructive_settlement(&row, "op_current"),
        Err(CommandLedgerError::StaleClaim)
    ));
    row.insert("status", Bson::Null);
    assert!(matches!(
        require_destructive_settlement(&row, ""),
        Err(CommandLedgerError::Corrupt)
    ));
    row.insert("op_lease", doc! {});
    assert!(matches!(
        require_destructive_settlement(&row, "op_current"),
        Err(CommandLedgerError::Corrupt)
    ));
    row.remove("op_lease");
    assert!(matches!(
        require_destructive_settlement(&row, "op_current"),
        Err(CommandLedgerError::StaleClaim)
    ));
}
