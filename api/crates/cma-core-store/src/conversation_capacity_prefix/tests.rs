use super::*;

#[tokio::test]
async fn capacity_prefix_writes_only_the_checked_plan_and_reports_the_result() {
    use std::cell::RefCell;

    let calls = RefCell::new(Vec::new());
    let row = doc! {"agent_capacity_prefix_v1": "retained"};
    let candidate = Bson::String("retained".into());
    for (candidate, count) in [
        (None, 0),
        (Some(candidate.clone()), 1),
        (Some(candidate), 0),
    ] {
        let plan = plan_write(&row, "agt_fixture", candidate).unwrap();
        let recorder = &calls;
        let result = apply_write(plan, |request| async move {
            recorder.borrow_mut().push(request);
            Ok(count)
        })
        .await;
        if calls.borrow().len() == 2 {
            assert!(matches!(
                result,
                Err(PrefixPersistenceError::Domain(SandboxStoreError::Conflict))
            ));
        } else {
            result.unwrap();
        }
    }
    assert_eq!(
        calls.into_inner(),
        [
            PrefixWrite {
                filter: doc! {"_id":"agt_fixture"},
                update: doc! {"$set":{"agent_capacity_prefix_v1":"retained"}}
            },
            PrefixWrite {
                filter: doc! {"_id":"agt_fixture"},
                update: doc! {"$set":{"agent_capacity_prefix_v1":"retained"}}
            },
        ]
    );
}
