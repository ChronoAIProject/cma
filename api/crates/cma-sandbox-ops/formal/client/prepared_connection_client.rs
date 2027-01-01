use vstd::prelude::*;

use cma_sandbox_ops::agent_worker::prepared_connection_rules::{
    prepare_connection_targets, selected_connection_prefix,
};

verus! {

pub fn check_prepared_connection_targets_rule() {
    let roster = &[Some("own"), Some(""), None, Some("own")];
    let empty = &[None, Some("own")];
    let selected = prepare_connection_targets(roster, "receipt");
    let empty_receipt = prepare_connection_targets(empty, "");
    proof {
        reveal_strlit("own");
        reveal_strlit("");
        reveal_strlit("receipt");
        reveal_with_fuel(selected_connection_prefix, 6);
        assert(roster@ =~= seq![Some("own"), Some(""), None, Some("own")]);
        assert(empty@ =~= seq![None, Some("own")]);
        assert(selected_connection_prefix(roster@, "receipt", 4) =~=
            seq![(0usize, "own"), (2usize, "receipt"), (3usize, "own")]);
        assert(selected_connection_prefix(empty@, "", 2) =~= seq![(1usize, "own")]);
    }
    let ghost expected = selected@ =~= seq![(0usize, "own"), (2usize, "receipt"), (3usize, "own")]
        && empty_receipt@ =~= seq![(1usize, "own")];
    assert(expected); // checks prepared_connection_targets_rule with check_prepared_connection_targets_rule in prepared_connection::prepared_targets_keep_exact_order_and_conversation
}

}

verus! {

pub fn check_prepared_connection_identity_rule() {
    use cma_sandbox_ops::agent_worker::prepared_connection_rules::{
        prepared_connection_identity_matches, PreparedConnectionIdentity,
    };
    let target = PreparedConnectionIdentity { sandbox: "sandbox", conversation: "conversation", generation: 5 };
    let same = prepared_connection_identity_matches(target, target);
    let changed_home = prepared_connection_identity_matches(
        PreparedConnectionIdentity { sandbox: "other", conversation: "conversation", generation: 5 },
        target,
    );
    let changed_generation = prepared_connection_identity_matches(
        PreparedConnectionIdentity { sandbox: "sandbox", conversation: "conversation", generation: 6 },
        target,
    );
    let changed_conversation = prepared_connection_identity_matches(
        PreparedConnectionIdentity { sandbox: "sandbox", conversation: "other", generation: 5 },
        target,
    );
    assert(same && !changed_home && !changed_generation && !changed_conversation); // checks prepared_connection_identity_rule with check_prepared_connection_identity_rule in prepared_connection::prepared_connection_checks_original_identity_and_fence
}

pub fn check_prepared_connection_fence_rule() {
    use cma_sandbox_ops::agent_worker::prepared_connection_rules::prepared_connection_fenced;
    let superseded = prepared_connection_fenced(Some(8), 7);
    let same = prepared_connection_fenced(Some(7), 7);
    let previous = prepared_connection_fenced(Some(6), 7);
    let absent = prepared_connection_fenced(None, 7);
    assert(superseded && !same && !previous && !absent); // checks prepared_connection_fence_rule with check_prepared_connection_fence_rule in prepared_connection::prepared_connection_checks_original_identity_and_fence
}

}
