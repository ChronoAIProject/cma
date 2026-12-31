use cma_runtime::slot_purge_plan::*;

#[test]
fn purge_binding_contract() {
    let old = PurgeWorktree {
        workspace: b"w",
        name: b"a",
    };
    let new = PurgeWorktree {
        workspace: b"w",
        name: b"bb",
    };
    let evidence = PurgeRetained {
        fence: 7,
        operation: "old",
        detail: 9u64,
    };
    let allowed = purge_binding(old, Some(new), Some(evidence), 8);
    let old = PurgeWorktree {
        workspace: b"w",
        name: b"a",
    };
    let new = PurgeWorktree {
        workspace: b"w",
        name: b"bb",
    };
    let evidence = PurgeRetained {
        fence: 7,
        operation: "old",
        detail: 9u64,
    };
    let stale = purge_binding(old, Some(new), Some(evidence), 7);
    let old = PurgeWorktree {
        workspace: b"w",
        name: b"a",
    };
    let evidence = PurgeRetained {
        fence: 7,
        operation: "old",
        detail: 9u64,
    };
    let retained = purge_binding(old, None, Some(evidence), 8);
    assert!(
        allowed == PurgeBinding::TreatAsUnbound
            && stale == PurgeBinding::Refuse
            && retained == PurgeBinding::CheckoutRetained("old", 9u64)
    );
}

#[test]
fn purge_inspection_contract() {
    let unbound = purge_inspection(&None::<u64>, Some(9u64));
    let bound = purge_inspection(&Some(7u64), Some(9u64));
    assert!(unbound == Some(9u64) && bound.is_none());
}

#[test]
fn purge_check_present_contract() {
    let present = purge_check_present(Some(7u64), 9u64);
    let absent = purge_check_present(None::<u64>, 9u64);
    assert!(present == Some(9u64) && absent.is_none());
}

#[test]
fn purge_absence_result_contract() {
    let absent = purge_absence_result::<u64>(Ok(true));
    let present = purge_absence_result::<u64>(Ok(false));
    let refused = purge_absence_result(Err(9u64));
    assert!(
        absent == PurgeAbsence::Continue
            && present == PurgeAbsence::Refuse
            && refused == PurgeAbsence::Fenced(9u64)
    );
}

#[test]
fn purge_preflight_contract() {
    let plan = purge_preflight(&7u64, &9u64);
    assert!(
        plan == [
            PurgePreflight::CheckPublication(&7u64),
            PurgePreflight::StopWriter(&7u64, &9u64)
        ]
    );
}

#[test]
fn purge_conflict_binding_contract() {
    let pending = purge_conflict_binding(Some((7u64, true)));
    let settled = purge_conflict_binding(Some((7u64, false)));
    assert!(pending == Some(7u64) && settled.is_none());
}

#[test]
fn purge_artifact_contract() {
    let bound = purge_artifact(Some(7u64), 9u64, 11u64);
    let absent = purge_artifact(None::<u64>, 9u64, 11u64);
    assert!(
        bound == PurgeArtifact::Trash(7u64, 9u64) && absent == PurgeArtifact::InspectHome(11u64)
    );
}

#[test]
fn purge_unbound_home_contract() {
    let absent = purge_unbound_home(None::<u64>);
    let occupied = purge_unbound_home(Some(7u64));
    assert!(absent && !occupied);
}

#[test]
fn purge_receipt_contract() {
    let receipt = purge_receipt(7u64, 9u64);
    assert!(receipt.operation == 7 && receipt.slot == 9 && receipt.live_processes == 0);
}

#[test]
fn purge_pending_conflict_contract() {
    let matching = purge_pending_conflict(true, Some(b"a"), b"a");
    let foreign = purge_pending_conflict(true, Some(b"bb"), b"a");
    let completed = purge_pending_conflict(false, None, b"a");
    assert!(matching && !foreign && !completed);
}

#[test]
fn purge_read_pending_contract() {
    let retained = purge_read_pending::<u64, u64>(Ok(Some(7)));
    let unreadable = purge_read_pending::<u64, u64>(Err(9));
    assert!(retained == Some(7u64) && unreadable.is_none());
}

#[test]
fn purge_pending_directory_contract() {
    let dir = purge_pending_directory(true, 7u64);
    let other = purge_pending_directory(false, 9u64);
    assert!(dir == Some(7u64) && other.is_none());
}

#[test]
fn purge_checkout_adoption_contract() {
    let pending = purge_checkout_adoption(Some((b"a", false)), b"a");
    let populated = purge_checkout_adoption(Some((b"a", true)), b"a");
    let foreign = purge_checkout_adoption(Some((b"bb", false)), b"a");
    let missing = purge_checkout_adoption(None, b"a");
    assert!(pending && !populated && !foreign && missing);
}

#[test]
fn purge_checkout_home_contract() {
    let missing = purge_checkout_home(&None::<u64>);
    let retained = purge_checkout_home(&Some(7u64));
    assert!(missing && !retained);
}

#[test]
fn purge_checkout_retained_contract() {
    let recorded = purge_checkout_retained::<u64, u64>(Ok(()), 7);
    let fenced = purge_checkout_retained(Err(9u64), 7u64);
    assert!(recorded == Ok(7u64) && fenced == Err(9u64));
}

#[test]
fn purge_checkout_identity_contract() {
    let current = CheckoutIdentity {
        operation: b"a",
        workspace: b"w",
        worktree: PurgeWorktree {
            workspace: b"w",
            name: b"bb",
        },
    };
    let expected = CheckoutIdentity {
        operation: b"a",
        workspace: b"w",
        worktree: PurgeWorktree {
            workspace: b"w",
            name: b"bb",
        },
    };
    let kind = CheckoutUse {
        registered: false,
        adoption: None,
        conversation: false,
        writer: false,
    };
    let accepted = purge_checkout_identity(current, expected, kind);
    let current = CheckoutIdentity {
        operation: b"a",
        workspace: b"w",
        worktree: PurgeWorktree {
            workspace: b"w",
            name: b"bb",
        },
    };
    let expected = CheckoutIdentity {
        operation: b"a",
        workspace: b"w",
        worktree: PurgeWorktree {
            workspace: b"w",
            name: b"bb",
        },
    };
    let kind = CheckoutUse {
        registered: false,
        adoption: None,
        conversation: false,
        writer: true,
    };
    let refused = purge_checkout_identity(current, expected, kind);
    assert!(accepted && !refused);
}
