use cma::store::account_erasure::profile_walk_rules::{
    profile_owned_root_prefix, profile_owner_prefix, profile_pop_pin, profile_retained_roots,
    profile_revision_prefix, profile_seed_flags, profile_seed_pending, profile_walk_after,
    profile_walk_child, profile_walk_children, profile_walk_next, profile_walk_projection_rule,
    profile_walk_rule, profile_walk_stopped, project_profile_walk, walk_profile_graph,
    ProfilePinParent, ProfileWalkFault, ProfileWalkNode, ProfileWalkOwner, ProfileWalkPin,
};
use vstd::prelude::*;

verus! {

fn profile_root_selection_keeps_every_owned_root() {
    let candidates: &[(&str, bool)] = &[("first", true), ("foreign", false), ("last", true)];
    proof! {
        reveal_with_fuel(profile_owned_root_prefix, 4);
        assert(profile_owned_root_prefix(candidates@, candidates@.len()) =~= seq!["first", "last"]);
    }
    let roots = profile_retained_roots(candidates);
    assert(roots@ =~= seq!["first", "last"]); // checks profile_retained_roots_rule with profile_root_selection_keeps_every_owned_root in store::account_erasure::profile_refs::discovery::retained_profile_graph_follows_the_last_edge_through_a_cycle
}

fn retained_graph_walk_proves_the_last_edge_and_first_missing_revision() {
    let graph = vec![
        ProfileWalkNode { seed: true, owner: ProfileWalkOwner::Owned, children: Some(vec![1, 2]) },
        ProfileWalkNode { seed: false, owner: ProfileWalkOwner::Owned, children: Some(vec![0]) },
        ProfileWalkNode { seed: false, owner: ProfileWalkOwner::Owned, children: Some(vec![3]) },
        ProfileWalkNode { seed: false, owner: ProfileWalkOwner::Owned, children: Some(vec![0]) },
        ProfileWalkNode { seed: false, owner: ProfileWalkOwner::Missing, children: None },
    ];
    let failed = vec![
        ProfileWalkNode { seed: true, owner: ProfileWalkOwner::Owned, children: Some(vec![1, 2]) },
        ProfileWalkNode { seed: false, owner: ProfileWalkOwner::Owned, children: Some(vec![3]) },
        ProfileWalkNode { seed: false, owner: ProfileWalkOwner::Owned, children: None },
        ProfileWalkNode { seed: false, owner: ProfileWalkOwner::Owned, children: Some(vec![]) },
    ];
    proof! {
        reveal_with_fuel(profile_seed_flags, 6);
        reveal_with_fuel(profile_seed_pending, 6);
        reveal_with_fuel(profile_walk_children, 4);
        reveal_with_fuel(profile_walk_after, 6);
        assert(profile_walk_after(graph@, 5).seen =~= seq![true, true, true, true, false]);
        assert(profile_walk_stopped(profile_walk_after(graph@, 5)));
        assert(profile_walk_after(graph@, 5).fault.is_none());
        assert(profile_walk_after(failed@, 4).seen =~= seq![true, true, true, false]);
        assert(profile_walk_after(failed@, 4).fault == Some(ProfileWalkFault::MissingRevision(2)));
    }
    let complete = walk_profile_graph(&graph);
    let partial = walk_profile_graph(&failed);
    assert(complete.discovered@ =~= seq![true, true, true, true, false] && complete.fault.is_none() && partial.discovered@ =~= seq![true, true, true, false] && partial.fault == Some(ProfileWalkFault::MissingRevision(2))); // checks profile_walk_rule with retained_graph_walk_proves_the_last_edge_and_first_missing_revision in store::account_erasure::profile_refs::discovery::retained_profile_graph_follows_the_last_edge_through_a_cycle
}

fn retained_graph_projection_keeps_every_discovered_revision_and_owner() {
    let pins: &[ProfileWalkPin<'_>] = &[
        ProfileWalkPin { key: "first:1", parent: ProfilePinParent::Owned { id: "first", subject: "account-a", kind: 0 } },
        ProfileWalkPin { key: "missing:1", parent: ProfilePinParent::MissingOwner },
        ProfileWalkPin { key: "unvisited:1", parent: ProfilePinParent::Owned { id: "unvisited", subject: "account-a", kind: 0 } },
        ProfileWalkPin { key: "last:1", parent: ProfilePinParent::Owned { id: "last", subject: "account-b", kind: 1 } },
    ];
    let discovered: &[bool] = &[true, true, false, true];
    proof! {
        reveal_with_fuel(profile_revision_prefix, 5);
        reveal_with_fuel(profile_owner_prefix, 5);
        assert(profile_revision_prefix(pins@, discovered@, pins@.len()) =~= seq!["first:1", "missing:1", "last:1"]);
        assert(profile_owner_prefix(pins@, discovered@, pins@.len()) =~= seq![("first", "account-a"), ("last", "account-b")]);
    }
    let retained = project_profile_walk(pins, discovered);
    let misaligned = project_profile_walk(pins, &[true]);
    assert((retained matches Some(result) && result.revisions@ =~= seq!["first:1", "missing:1", "last:1"] && result.owners@ =~= seq![("first", "account-a"), ("last", "account-b")]) && misaligned.is_none()); // checks profile_walk_projection_rule with retained_graph_projection_keeps_every_discovered_revision_and_owner in store::account_erasure::profile_refs::discovery::retained_profile_graph_follows_the_last_edge_through_a_cycle
}

}
