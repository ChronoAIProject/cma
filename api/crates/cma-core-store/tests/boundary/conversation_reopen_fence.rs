use cma_core_store::conversation_reopen_fence::{
    apply, reopen_update, restart_filter,
    rules::{reopen_match, reopen_plan},
    ReopenWrite, RestartFilter,
};
use mongodb::bson::doc;

#[tokio::test]
async fn reopen_fences_agent_before_sandbox_and_stops_on_refusal() {
    for (validation, restart, refused, expected, effects) in [
        (Err("invalid guard"), Some(17), false, Err("stale"), &[][..]),
        (Err("invalid guard"), None, false, Err("stale"), &[][..]),
        (Ok(()), Some(17), true, Err("unmatched"), &[("agent", 17)]),
        (
            Ok(()),
            Some(17),
            false,
            Ok(()),
            &[("agent", 17), ("sandbox", 0)],
        ),
        (Ok(()), None, false, Ok(()), &[("sandbox", 0)]),
    ] {
        let mut recorded = Vec::new();
        let result = apply(
            &mut recorded,
            reopen_plan(validation, restart),
            || "stale",
            |recorded, write| async move {
                match write {
                    ReopenWrite::Agent(key) => {
                        recorded.push(("agent", key));
                        if refused {
                            return Err("unmatched");
                        }
                    }
                    ReopenWrite::Sandbox => recorded.push(("sandbox", 0)),
                }
                Ok(recorded)
            },
        )
        .await;
        assert_eq!(result, expected);
        assert_eq!(recorded, effects);
    }
}

#[test]
fn restart_filter_keeps_original_field_order_and_values() {
    let actual = restart_filter(RestartFilter {
        agent: "agt_probe",
        revision: 21,
        lease: doc! {"op_fence": 7_i64}.into(),
        owner: "usr_probe",
        restart_operation: "restart",
        fence: 7,
        open_operation: "open",
        open_request_sha256: "digest",
        live_lease: doc! {"$gt": ["$until", "$$NOW"]}.into(),
    });
    let expected = doc! {
        "_id": "agt_probe",
        "revision": 21_i64,
        "op_lease": {"op_fence": 7_i64},
        "status": "restarting",
        "owner": "usr_probe",
        "control_restart_active_v1.operation_id": "restart",
        "agent_restart_dispatch.operation_id": "restart",
        "agent_restart_dispatch.write_fence": 7_i64,
        "agent_restart_dispatch.attachment.operation_id": "open",
        "agent_restart_dispatch.attachment.request_sha256": "digest",
        "$expr": {"$gt": ["$until", "$$NOW"]},
    };
    assert_eq!(actual.to_vec().unwrap(), expected.to_vec().unwrap());
    assert_eq!(
        reopen_update(),
        doc! {"$inc": {"agent_conversation_reopen_fence": 1_i64}}
    );
}

#[test]
fn reopen_requires_exactly_one_record_match() {
    assert!(!reopen_match(0));
    assert!(reopen_match(1));
    assert!(!reopen_match(2));
    assert!(!reopen_match(u64::MAX));
}
