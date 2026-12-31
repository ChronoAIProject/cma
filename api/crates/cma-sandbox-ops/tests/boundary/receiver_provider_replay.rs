use cma_sandbox_ops::worker::receiver_provider_replay::cold_rollback_evidence;

#[tokio::test]
async fn cold_rollback_reads_stop_at_the_first_evidence_or_store_error() {
    use std::cell::RefCell;

    for (answers, expected, reads) in [
        ([Ok(true), Ok(true), Ok(true)], Ok(true), &["journal"][..]),
        (
            [Ok(false), Ok(true), Ok(true)],
            Ok(true),
            &["journal", "detached"],
        ),
        (
            [Ok(false), Ok(false), Ok(true)],
            Ok(true),
            &["journal", "detached", "guard"],
        ),
        (
            [Ok(false), Ok(false), Ok(false)],
            Ok(false),
            &["journal", "detached", "guard"],
        ),
        (
            [Err("journal"), Ok(true), Ok(true)],
            Err("journal"),
            &["journal"],
        ),
        (
            [Ok(false), Err("detached"), Ok(true)],
            Err("detached"),
            &["journal", "detached"],
        ),
        (
            [Ok(false), Ok(false), Err("guard")],
            Err("guard"),
            &["journal", "detached", "guard"],
        ),
    ] {
        let observed = RefCell::new(Vec::new());
        let read = |source, answer| {
            let observed = &observed;
            async move {
                observed.borrow_mut().push(source);
                answer
            }
        };
        let result = cold_rollback_evidence(
            read("journal", answers[0]),
            read("detached", answers[1]),
            read("guard", answers[2]),
        )
        .await;
        assert_eq!(result, expected);
        assert_eq!(observed.into_inner().as_slice(), reads);
    }
}
