use cma_core_store::sandbox_transactions::command_successor_rules::{
    lifecycle_admission_action, lost_revive_placement, successor_name, OperationName,
    SuccessorAuthority, SuccessorRefusal,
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

    pub fn every_authority_has_its_own_name(command: u64, revision: u64) {
        proof {
            reveal_strlit("m1");
            reveal_strlit("m2");
            assert("m1"@[1] != "m2"@[1]);
        }
        let shards: [u16; 1] = [9];
        assert(shards@[0] == 9u16);
        let lost = SuccessorAuthority::<u64>::LostRevive { revision: 3, member: "m1", shards: &shards };
        let control = successor_name(Some((3, "m2")), SuccessorAuthority::Control(command), 9, MajorOpKind::PauseSandbox, u64::MAX);
        let admission = successor_name(Some((3, "m2")), SuccessorAuthority::<u64>::Command, 9, MajorOpKind::PauseSandbox, u64::MAX);
        let loss = successor_name(Some((3, "m1")), lost, 9, MajorOpKind::ReviveSandbox, 5);
        let last = successor_name(Some((3, "m1")), lost, 9, MajorOpKind::ReviveSandbox, u64::MAX);
        let moved = successor_name(Some((4, "m1")), lost, 9, MajorOpKind::ReviveSandbox, 5);
        let foreign = successor_name(Some((3, "m2")), lost, 9, MajorOpKind::ReviveSandbox, 5);
        let unplaced = successor_name(None, lost, 9, MajorOpKind::ReviveSandbox, u64::MAX);
        let ghost exact = control is Ok && (control->Ok_0).0@ == "m2"@ && (control->Ok_0).1 == OperationName::Control(command)
            && admission is Ok && ((admission->Ok_0).1 matches OperationName::Admission(action) && action@ == "pause.admit"@)
            && loss is Ok && (loss->Ok_0).1 == OperationName::<u64>::Loss(6)
            && last == Err::<(&str, OperationName<u64>), SuccessorRefusal>(SuccessorRefusal::Conflict)
            && moved == Err::<(&str, OperationName<u64>), SuccessorRefusal>(SuccessorRefusal::Conflict)
            && foreign == Err::<(&str, OperationName<u64>), SuccessorRefusal>(SuccessorRefusal::Conflict)
            && unplaced == Err::<(&str, OperationName<u64>), SuccessorRefusal>(SuccessorRefusal::Unplaced);
        assert(exact); // checks successor_name_rule with command_successor_client::every_authority_has_its_own_name in command_successor::every_authority_names_its_own_operation
    }
}
