use cma_core_store::conversation_pending_approvals::{
    pending_with,
    rules::{suffix, Suffix},
    ApprovalHead,
};

#[test]
fn only_certified_long_history_uses_the_exact_suffix_budget() {
    assert_eq!(
        suffix(true, false, true, 201),
        Some(Suffix {
            after: 1,
            through: 201,
            bytes: 4_194_304
        })
    );
    assert_eq!(suffix(true, true, false, 200), None);
    assert_eq!(suffix(false, true, true, 201), None);
    assert_eq!(suffix(true, false, false, 201), None);
}

#[tokio::test]
async fn failed_suffix_reset_runs_the_full_snapshot_in_order() {
    let head = ApprovalHead {
        bounded_reads: true,
        verified_prefix: true,
        segmented: false,
        last: 301,
    };
    let mut calls = Vec::new();
    let pending = pending_with(
        &mut calls,
        head,
        |calls, plan| async move {
            assert_eq!(
                (plan.after, plan.through, plan.bytes),
                (101, 301, 4_194_304)
            );
            calls.push("suffix");
            Ok::<_, &str>((calls, None))
        },
        |calls, through| async move {
            assert_eq!(through, 301);
            calls.push("prefix");
            Ok(vec![7])
        },
    )
    .await
    .unwrap();
    assert_eq!(calls, ["suffix", "prefix"]);
    assert_eq!(pending, [7]);

    let pending = pending_with(
        &mut (),
        head,
        |port, _| async move { Ok::<_, &str>((port, Some(Vec::<u64>::new()))) },
        |_, _| async { panic!("a proved empty result needs no prefix read") },
    )
    .await
    .unwrap();
    assert!(pending.is_empty());

    let refused = pending_with(
        &mut (),
        head,
        |_, _| async { Err::<(_, Option<Vec<u64>>), _>("suffix unavailable") },
        |_, _| async { panic!("a database error stops the snapshot read") },
    )
    .await;
    assert_eq!(refused, Err("suffix unavailable"));
}
