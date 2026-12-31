use std::cell::RefCell;
use std::sync::atomic::AtomicBool;

use cma_trigger::pending_home_readiness::readiness;
use cma_trigger::pending_home_readiness_rules::{
    PendingHomeIndexInspection as Inspection, PendingHomeReadinessError as Refusal,
};
use mongodb::bson::doc;

#[tokio::test]
async fn pending_home_readiness_observes_activation_and_exact_index() {
    let retained = doc! {"name": "observed-index"};
    let exact = doc! {
        "name": "sandbox_admissions_reserved_launch_homes",
        "key": {"state": 1, "_id": 1},
        "partialFilterExpression": {"_id.scope": "launch_home_capacity", "state": "reserved"},
    };
    let calls = RefCell::new(Vec::new());
    for (enabled, active, observed, missing, expected, expected_calls) in [
        (false, false, Ok(None), Ok(0), Err(Refusal::Disabled), 0),
        (
            true,
            false,
            Ok(None),
            Ok(0),
            Err(Refusal::CapacityInactive),
            0,
        ),
        (true, true, Ok(None), Ok(0), Err(Refusal::IndexMissing), 1),
        (
            true,
            true,
            Err(Inspection::DefinitionMismatch),
            Ok(0),
            Err(Refusal::IndexMismatch),
            1,
        ),
        (
            true,
            true,
            Err(Inspection::Unavailable),
            Ok(0),
            Err(Refusal::Unavailable),
            1,
        ),
        (
            true,
            true,
            Ok(Some(vec![retained.clone()])),
            Ok(0),
            Ok(()),
            2,
        ),
        (
            true,
            true,
            Ok(Some(vec![retained.clone()])),
            Ok(1),
            Err(Refusal::IndexMissing),
            2,
        ),
        (
            true,
            true,
            Ok(Some(vec![retained.clone()])),
            Err("index drift"),
            Err(Refusal::IndexMismatch),
            2,
        ),
    ] {
        calls.borrow_mut().clear();
        let result = readiness(
            enabled,
            &AtomicBool::new(active),
            async {
                calls.borrow_mut().push("inspect");
                observed
            },
            |indexes, desired| {
                calls.borrow_mut().push("compare");
                assert_eq!(indexes, std::slice::from_ref(&retained));
                assert_eq!(desired, &exact);
                assert_eq!(
                    desired
                        .get_document("key")
                        .unwrap()
                        .keys()
                        .collect::<Vec<_>>(),
                    ["state", "_id"]
                );
                missing.map(|count| vec![exact.clone(); count])
            },
        )
        .await;
        assert_eq!(result, expected);
        assert_eq!(
            calls.borrow().as_slice(),
            &["inspect", "compare"][..expected_calls]
        );
    }
}
