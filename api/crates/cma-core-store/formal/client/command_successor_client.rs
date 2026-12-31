use cma_core_store::sandbox_transactions::command_successor_rules::{
    lifecycle_admission_action, lost_revive_placement,
};
use cma_sandbox_domain::lease::MajorOpKind;
use vstd::prelude::*;

verus! {
    pub fn only_the_current_owner_continues_a_lost_revive() {
        proof {
            reveal_strlit("m1");
            reveal_strlit("m2");
            assert("m1"@[1] != "m2"@[1]);
        }
        let shards: [u16; 2] = [4, 9];
        assert(shards@[1] == 9u16);
        let accepted = lost_revive_placement(3, "m1", 3, "m1", &shards, 9);
        let moved = lost_revive_placement(4, "m1", 3, "m1", &shards, 9);
        let foreign = lost_revive_placement(3, "m2", 3, "m1", &shards, 9);
        let unassigned = lost_revive_placement(3, "m1", 3, "m1", &shards, 5);
        assert(accepted && !moved && !foreign && !unassigned); // checks lost_revive_placement_rule with command_successor_client::only_the_current_owner_continues_a_lost_revive in command_successor::only_the_current_owner_continues_a_lost_revive
    }

    pub fn pause_and_revive_have_their_own_admission_names() {
        let pause = lifecycle_admission_action(MajorOpKind::PauseSandbox);
        let revive = lifecycle_admission_action(MajorOpKind::ReviveSandbox);
        assert(pause@ == "pause.admit"@ && revive@ == "revive.admit"@); // checks lifecycle_admission_action_rule with command_successor_client::pause_and_revive_have_their_own_admission_names in command_successor::pause_and_revive_have_their_own_admission_names
    }
}
