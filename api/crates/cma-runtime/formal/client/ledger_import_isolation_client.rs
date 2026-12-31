use cma_runtime::filesystem_rules::PathPart;
use cma_runtime::ledger_import_isolation::{
    isolation_can_observe_ancestor, isolation_has_ancestor, isolation_lineage_step,
    isolation_protected_root,
};
use vstd::prelude::*;

verus! {

pub fn check_ancestor() {
    let rows: &[(u64, u64)] = &[(1u64, 2u64), (3u64, 4u64)];
    assert(rows@ =~= seq![(1u64, 2u64), (3u64, 4u64)]);
    let exact = isolation_has_ancestor(rows, (3, 4));
    assert(exists|i: int| 0 <= i < rows@.len() && #[trigger] rows@[i] == (3u64, 4u64)) by {
        assert(rows@[1] == (3u64, 4u64));
    }
    let different_device = isolation_has_ancestor(rows, (1, 4));
    assert(exact && !different_device); // checks isolation_ancestor_rule with ledger_import_isolation_client::check_ancestor in ledger_import_isolation::ancestor_requires_the_same_device_and_inode
    let different_inode = isolation_has_ancestor(rows, (3, 2));
    assert(!different_inode);
}

pub fn check_protected_root() {
    let parent: &[PathPart<'_>] = &[PathPart::Root, PathPart::Normal(b"home")];
    let child: &[PathPart<'_>] = &[PathPart::Root, PathPart::Normal(b"home"), PathPart::Normal(b"x")];
    let neighbor: &[PathPart<'_>] = &[PathPart::Root, PathPart::Normal(b"home2")];
    let empty: &[(u64, u64)] = &[];
    assert(parent@ =~= seq![PathPart::Root, PathPart::Normal(b"home")]);
    assert(child@ =~= seq![PathPart::Root, PathPart::Normal(b"home"), PathPart::Normal(b"x")]);
    assert(neighbor@ =~= seq![PathPart::Root, PathPart::Normal(b"home2")]);
    assert(empty@.len() == 0);
    let inside = isolation_protected_root(child, parent, (1, 2), (1, 2), empty);
    let contains = isolation_protected_root(parent, child, (1, 2), (1, 2), empty);
    let changed = isolation_protected_root(child, parent, (1, 2), (1, 3), empty);
    assert(inside is Overlap && contains is Overlap && changed is Changed); // checks isolation_root_rule with ledger_import_isolation_client::check_protected_root in ledger_import_isolation::protected_root_refuses_a_changed_identity_before_any_overlap
    let rows: &[(u64, u64)] = &[(1u64, 2u64)];
    assert(rows@ =~= seq![(1u64, 2u64)]);
    assert(exists|i: int| 0 <= i < rows@.len() && #[trigger] rows@[i] == (1u64, 2u64)) by {
        assert(rows@[0] == (1u64, 2u64));
    }
    let physical = isolation_protected_root(neighbor, parent, (1, 2), (1, 2), rows);
    assert(physical is Overlap);
}

pub fn check_depth() {
    let last = isolation_can_observe_ancestor(255);
    let refused = isolation_can_observe_ancestor(256);
    assert(last && !refused); // checks isolation_depth_rule with ledger_import_isolation_client::check_depth in ledger_import_isolation::lineage_checks_the_limit_before_the_next_observation
}

pub fn check_lineage_step() {
    let rows: &[(u64, u64)] = &[(1u64, 2u64), (3u64, 4u64)];
    assert(rows@ =~= seq![(1u64, 2u64), (3u64, 4u64)]);
    let root = isolation_lineage_step(rows, (3, 4));
    let cycle = isolation_lineage_step(rows, (1, 2));
    assert(exists|i: int| 0 <= i < rows@.len() && #[trigger] rows@[i] == (1u64, 2u64)) by {
        assert(rows@[0] == (1u64, 2u64));
    }
    assert(root is Root && cycle is Cycle); // checks isolation_lineage_rule with ledger_import_isolation_client::check_lineage_step in ledger_import_isolation::immediate_repeat_is_root_but_earlier_repeat_is_cycle
    let unseen = isolation_lineage_step(rows, (1, 4));
    assert(unseen is Descend);
}

}
