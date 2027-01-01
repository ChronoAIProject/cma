use std::cell::Cell;

use cma_core_store::sandbox_transactions::stop_receipt_rules::{
    stop_answered, stop_parents_kept, stop_receipt_kept, StopOperation, StopParentRevisions,
    StoppedRuntime,
};
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

const STOP: StopOperation = StopOperation {
    kind: MajorOpKind::StopAgent,
    phase: OpExecPhase::Executing,
};
const RUNTIME: StoppedRuntime<'static> = StoppedRuntime {
    generation: 7,
    boot: "boot",
    home: "home",
};

#[test]
fn a_stop_receipt_needs_its_operation_its_runtime_and_its_time() {
    assert!(stop_receipt_kept(STOP, RUNTIME, || true, || Some(9)));
    for operation in [
        StopOperation {
            kind: MajorOpKind::RestartAgent,
            ..STOP
        },
        StopOperation {
            kind: MajorOpKind::DeleteAgent,
            ..STOP
        },
        StopOperation {
            phase: OpExecPhase::FencingRollback,
            ..STOP
        },
    ] {
        // Another operation is refused before its reply or its time is read.
        let refused = stop_receipt_kept(
            operation,
            RUNTIME,
            || panic!("the reply was read"),
            || panic!("the time was read"),
        );
        assert!(!refused);
    }
    for runtime in [
        StoppedRuntime {
            generation: 0,
            ..RUNTIME
        },
        StoppedRuntime {
            boot: "",
            ..RUNTIME
        },
        StoppedRuntime {
            home: "",
            ..RUNTIME
        },
    ] {
        assert!(!stop_receipt_kept(
            STOP,
            runtime,
            || true,
            || panic!("the time was read")
        ));
    }
    assert!(!stop_receipt_kept(
        STOP,
        RUNTIME,
        || false,
        || panic!("the time was read")
    ));
    assert!(!stop_receipt_kept(STOP, RUNTIME, || true, || None));
}

#[test]
fn a_stop_is_settled_only_for_its_reply_at_a_readable_time() {
    assert!(stop_answered(|| true, || Some(0)));
    assert!(!stop_answered(|| true, || None));
    assert!(!stop_answered(|| false, || panic!("the time was read")));
}

#[test]
fn a_stop_keeps_its_agent_its_parents_and_its_runtime() {
    let revisions = StopParentRevisions {
        sandbox: 3,
        workspace: 5,
        worktree: 8,
    };
    let asked = Cell::new(0);
    let runtime = |same: bool| {
        let asked = &asked;
        move || {
            asked.set(asked.get() + 1);
            same
        }
    };
    assert!(stop_parents_kept(true, revisions, revisions, runtime(true)));
    assert!(!stop_parents_kept(
        true,
        revisions,
        revisions,
        runtime(false)
    ));
    assert_eq!(asked.get(), 2);
    assert!(!stop_parents_kept(
        false,
        revisions,
        revisions,
        runtime(true)
    ));
    for observed in [
        StopParentRevisions {
            sandbox: 4,
            ..revisions
        },
        StopParentRevisions {
            workspace: 6,
            ..revisions
        },
        StopParentRevisions {
            worktree: 9,
            ..revisions
        },
        StopParentRevisions {
            sandbox: 5,
            workspace: 3,
            ..revisions
        },
    ] {
        assert!(!stop_parents_kept(true, revisions, observed, runtime(true)));
        assert!(!stop_parents_kept(true, observed, revisions, runtime(true)));
    }
    // A moved parent is refused before the runtime is compared.
    assert_eq!(asked.get(), 2);
}
