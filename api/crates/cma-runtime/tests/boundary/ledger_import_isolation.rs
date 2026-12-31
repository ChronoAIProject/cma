use cma_runtime::filesystem_rules::PathPart::{Normal, Root};
use cma_runtime::ledger_import_isolation::{
    LineageStep, ProtectedRoot, isolation_can_observe_ancestor, isolation_has_ancestor,
    isolation_lineage_step, isolation_protected_root,
};

#[test]
fn ancestor_requires_the_same_device_and_inode() {
    let ancestors = [(23, 42), (24, 43)];
    assert!(isolation_has_ancestor(&ancestors, (24, 43)));
    assert!(!isolation_has_ancestor(&ancestors, (23, 43)));
    assert!(!isolation_has_ancestor(&ancestors, (24, 42)));
}

#[test]
fn protected_root_refuses_a_changed_identity_before_any_overlap() {
    let home = [Root, Normal(b"home")];
    let child = [Root, Normal(b"home"), Normal(b"child")];
    let neighbor = [Root, Normal(b"homes")];
    let held = (1, 2);
    assert_eq!(
        isolation_protected_root(&child, &home, held, (1, 3), &[held]),
        ProtectedRoot::Changed,
    );
    assert_eq!(
        isolation_protected_root(&child, &home, held, held, &[]),
        ProtectedRoot::Overlap,
    );
    assert_eq!(
        isolation_protected_root(&home, &child, held, held, &[]),
        ProtectedRoot::Overlap,
    );
    assert_eq!(
        isolation_protected_root(&neighbor, &home, held, held, &[held]),
        ProtectedRoot::Overlap,
    );
    assert_eq!(
        isolation_protected_root(&neighbor, &home, held, held, &[(1, 3)]),
        ProtectedRoot::Separate,
    );
}

#[test]
fn lineage_checks_the_limit_before_the_next_observation() {
    assert!(isolation_can_observe_ancestor(255));
    assert!(!isolation_can_observe_ancestor(256));
}

#[test]
fn immediate_repeat_is_root_but_earlier_repeat_is_cycle() {
    let ancestors = [(23, 42), (24, 43)];
    assert_eq!(
        isolation_lineage_step(&ancestors, (24, 43)),
        LineageStep::Root
    );
    assert_eq!(
        isolation_lineage_step(&ancestors, (23, 42)),
        LineageStep::Cycle
    );
    assert_eq!(
        isolation_lineage_step(&ancestors, (24, 42)),
        LineageStep::Descend
    );
    assert_eq!(isolation_lineage_step(&[], (24, 42)), LineageStep::Descend);
}
