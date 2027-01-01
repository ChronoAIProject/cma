use cma_sandbox_domain::background_checkpoint_records::{
    same_background_checkpoint_work, BackgroundCheckpointWork,
};
use serde_json::json;

#[test]
fn retains_schedule_and_writer_lease() {
    let stored = json!({
        "ready_at": "ready", "next_fence": 3, "attempts": 1,
        "lease": {"holder": "member", "fence": 2, "expires_at": "later"},
    });
    let mut historical = stored.clone();
    historical["step"] = json!({"kind": "run_lifecycle_operation"});
    let before: BackgroundCheckpointWork = serde_json::from_value(historical).unwrap();
    assert_eq!(serde_json::to_value(&before).unwrap(), stored);
    assert!(same_background_checkpoint_work(&before, &before.clone()));
    for (pointer, changed) in [
        ("/ready_at", json!("another")),
        ("/next_fence", json!(4)),
        ("/attempts", json!(2)),
        ("/lease", json!(null)),
        ("/lease/holder", json!("other")),
        ("/lease/fence", json!(1)),
        ("/lease/expires_at", json!("earlier")),
    ] {
        let mut altered = stored.clone();
        *altered.pointer_mut(pointer).unwrap() = changed;
        let after: BackgroundCheckpointWork = serde_json::from_value(altered).unwrap();
        assert_ne!(before, after, "{pointer}");
        assert!(
            !same_background_checkpoint_work(&before, &after),
            "{pointer}"
        );
    }
}
