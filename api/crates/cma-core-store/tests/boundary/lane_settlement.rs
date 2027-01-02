use cma_core_store::agent_commands::lane_records::require_destructive_settlement;
use layer2_core::sandbox::agent_io::CommandLedgerError::{Corrupt, StaleClaim};
use mongodb::bson::{doc, Document};

fn agent_with_lease(kind: &str, status: &str) -> Document {
    doc! {
        "status": status,
        "op_lease": {
            "op_id":"operation-1",
            "op_kind":kind,
            "op_fence":7_i64,
            "owner_member":"fixture-manager",
            "lease_until_ms":150_i64,
            "deadline_at_ms":250_i64,
            "phase":"executing"
        }
    }
}

#[test]
fn destructive_settlement_requires_the_original_operation_and_status() {
    for status in ["stopping", "stopped"] {
        let agent = agent_with_lease("stop_agent", status);
        assert_eq!(
            require_destructive_settlement(&agent, "operation-1"),
            Ok(())
        );
    }
    for kind in ["delete_agent", "remove_workspace", "retire_sandbox"] {
        for status in ["deleting", "deleted"] {
            let agent = agent_with_lease(kind, status);
            assert_eq!(
                require_destructive_settlement(&agent, "operation-1"),
                Ok(())
            );
        }
        let agent = agent_with_lease(kind, "stopped");
        assert_eq!(
            require_destructive_settlement(&agent, "operation-1"),
            Err(StaleClaim)
        );
    }

    let agent = agent_with_lease("stop_agent", "deleting");
    assert_eq!(
        require_destructive_settlement(&agent, "operation-1"),
        Err(StaleClaim)
    );
    let agent = agent_with_lease("pause_sandbox", "stopping");
    assert_eq!(
        require_destructive_settlement(&agent, "operation-1"),
        Err(StaleClaim)
    );

    let mut agent = agent_with_lease("delete_agent", "deleting");
    assert_eq!(
        require_destructive_settlement(&agent, "operation-2"),
        Err(StaleClaim)
    );
    agent
        .get_document_mut("op_lease")
        .unwrap()
        .insert("op_id", "");
    assert_eq!(require_destructive_settlement(&agent, ""), Err(StaleClaim));
    agent.insert("status", "unknown");
    assert_eq!(
        require_destructive_settlement(&agent, "operation-2"),
        Err(Corrupt)
    );
    agent.insert("op_lease", doc! {"op_id": "operation-1"});
    assert_eq!(
        require_destructive_settlement(&agent, "operation-1"),
        Err(Corrupt)
    );
    agent.remove("op_lease");
    assert_eq!(
        require_destructive_settlement(&agent, "operation-1"),
        Err(StaleClaim)
    );
}

#[test]
fn lane_read_preserves_width_default_and_lease_custody() {
    use cma_core_store::agent_commands::lane_records::{fields, invalid_counters, read};
    use mongodb::bson::Bson;

    let old = doc! {"_id": "agt_fixture", "document_schema_version": 1_i32, "last_order": 4_i64};
    let lane = read(&old, "agt_fixture").unwrap();
    assert_eq!((lane.last_order, lane.next_fence), (4, 1));
    assert_eq!(
        fields(&lane).unwrap(),
        doc! {"document_schema_version": 1_i64, "last_order": 4_i64, "next_fence": 1_i64, "lease": Bson::Null}
    );
    assert_eq!(read(&old, "agt_other").unwrap_err(), Corrupt);
    assert_eq!(invalid_counters(&old), Ok(false));
    for field in ["last_order", "next_fence"] {
        for (bad, expected) in [
            (Bson::Int32(0), Err(Corrupt)),
            (Bson::Null, Err(Corrupt)),
            (Bson::Int64(0), Ok(true)),
            (Bson::Int64(-1), Ok(true)),
        ] {
            let mut row = old.clone();
            row.insert(field, bad);
            assert_eq!(read(&row, "agt_fixture").unwrap_err(), Corrupt);
            assert_eq!(invalid_counters(&row), expected);
        }
    }
    let both = doc! {"last_order": 0_i64, "next_fence": "unreadable"};
    assert_eq!(invalid_counters(&both), Err(Corrupt));
    assert_eq!(invalid_counters(&doc! {}), Ok(false));

    let mut current = old;
    current.insert("next_fence", 8_i64);
    current.insert("lease", doc! {
        "claim": {"agent_id": "agt_fixture", "command_id": "command-1", "holder": "fixture-holder", "fence": 7_i64},
        "expires_at": "2026-01-01T00:00:01Z"
    });
    let lane = read(&current, "agt_fixture").unwrap();
    assert_eq!(lane.lease.unwrap().claim.fence, 7);
    for (field, bad) in [
        ("fence", Bson::Int64(0)),
        ("fence", Bson::Int64(8)),
        ("agent_id", Bson::String("agt_other".into())),
    ] {
        let mut row = current.clone();
        row.get_document_mut("lease")
            .unwrap()
            .get_document_mut("claim")
            .unwrap()
            .insert(field, bad);
        assert_eq!(read(&row, "agt_fixture").unwrap_err(), Corrupt);
    }
    current
        .get_document_mut("lease")
        .unwrap()
        .insert("expires_at", "invalid");
    assert_eq!(read(&current, "agt_fixture").unwrap_err(), Corrupt);
}

#[test]
fn lane_fields_refuse_a_counter_outside_the_signed_range() {
    use cma_core_store::agent_commands::lane_records::{fields, read};
    use layer2_core::sandbox::agent_io::CommandLane;

    let row = doc! {"_id": "agt_fixture", "document_schema_version": 1_i64, "last_order": 4_i64, "next_fence": 8_i64, "lease": {
        "claim": {"agent_id": "agt_fixture", "command_id": "command-1", "holder": "fixture-holder", "fence": 7_i64},
        "expires_at": "2026-01-01T00:00:01Z"
    }};
    let lane = read(&row, "agt_fixture").unwrap();
    let mut stored = fields(&lane).unwrap();
    stored.insert("_id", "agt_fixture");
    assert_eq!(
        read(&stored, "agt_fixture")
            .unwrap()
            .lease
            .unwrap()
            .claim
            .fence,
        7
    );

    let largest = i64::MAX as u64;
    for (last_order, next_fence, fits) in [
        (largest, largest, true),
        (largest + 1, 1, false),
        (1, largest + 1, false),
    ] {
        let lane = CommandLane {
            last_order,
            next_fence,
            lease: None,
        };
        match fields(&lane) {
            Ok(row) => {
                assert!(fits);
                assert_eq!(row.get_i64("last_order").unwrap(), i64::MAX);
                assert_eq!(row.get_i64("next_fence").unwrap(), i64::MAX);
            }
            Err(error) => {
                assert!(!fits);
                assert_eq!(error, Corrupt);
            }
        }
    }
}
