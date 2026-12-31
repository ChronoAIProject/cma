use cma_core_store::sandbox_transactions::{
    pause_roster::{
        retained_page_complete, revive_agent_slot_available, roster_step, roster_workspace_matches,
        RosterStep,
    },
    pause_source::{pause_source_authority_matches, PauseReplayTarget, RetainedPauseSource},
};
use vstd::prelude::*;

verus! {
    pub fn check_pause_source_authority(
        retained: &RetainedPauseSource<'_>,
        target: &PauseReplayTarget<'_>,
    ) {
        proof {
            reveal_strlit("boot");
            reveal_strlit("replacement");
        }
        let stopped = RetainedPauseSource {
            runtime_id: "runtime", boot_id: Some("boot"), home_identity: "home",
            binding_generation: Some(7), generation_high_water: 7,
            runtime_image: "image", stored_image: Some("image"),
        };
        let request = PauseReplayTarget {
            runtime_id: "runtime", boot_id: "boot", home_identity: "home", generation: 7,
        };
        let accepted = pause_source_authority_matches(retained, target);
        let exact = pause_source_authority_matches(&stopped, &request);
        let replacement = pause_source_authority_matches(
            &stopped, &PauseReplayTarget { boot_id: "replacement", ..request },
        );
        let ghost same_source = retained.runtime_id@ == target.runtime_id@
            && (retained.boot_id matches Some(boot) && boot@ == target.boot_id@)
            && retained.home_identity@ == target.home_identity@
            && retained.binding_generation == Some(target.generation)
            && retained.generation_high_water == target.generation
            && (retained.stored_image matches Some(image) && image@ == retained.runtime_image@);
        assert(accepted == same_source && exact && !replacement); // checks pause_source_authority_rule as retained_pause_source_authority with pause_store_intake_client::check_pause_source_authority in pause_store_intake::retained_pause_source_preserves_every_coordinate
    }

    pub fn check_revive_agent_slot(captured: usize, capacity: u32) {
        let available = revive_agent_slot_available(captured, capacity);
        let last = revive_agent_slot_available(255, 256);
        let full = revive_agent_slot_available(256, 256);
        let empty = revive_agent_slot_available(0, 0);
        assert((available ==> (captured as int) < capacity as int) && last && !full && !empty); // checks revive_agent_slot_rule as retained_revive_agent_slot with pause_store_intake_client::check_revive_agent_slot in pause_store_intake::pause_page_capacity_is_exclusive
    }

    pub fn check_roster_workspace(stored: (&str, &str), sandbox_id: &str, owner: &str) {
        proof {
            reveal_strlit("sandbox");
            reveal_strlit("owner");
            reveal_strlit("other");
        }
        let accepted = roster_workspace_matches(stored, sandbox_id, owner);
        let matches = roster_workspace_matches(("sandbox", "owner"), "sandbox", "owner");
        let wrong_sandbox = roster_workspace_matches(("other", "owner"), "sandbox", "owner");
        let wrong_owner = roster_workspace_matches(("sandbox", "other"), "sandbox", "owner");
        assert((accepted ==> stored.0@ == sandbox_id@ && stored.1@ == owner@) && matches && !wrong_sandbox && !wrong_owner); // checks roster_workspace_rule as retained_roster_workspace with pause_store_intake_client::check_roster_workspace in pause_store_intake::pause_roster_workspace_matches_both_parent_and_owner
    }

    pub fn check_retained_page(id: u64, error: u8) {
        let last = retained_page_complete(None::<Result<u64, u8>>);
        let longer = retained_page_complete::<u64, u8>(Some(Ok(id)));
        let malformed = retained_page_complete::<u64, u8>(Some(Err(error)));
        let ghost exact = last == Ok::<bool, u8>(true) && longer == Ok::<bool, u8>(false) && malformed == Err::<bool, u8>(error);
        assert(exact); // checks retained_page_rule with pause_store_intake_client::check_retained_page in pause_store_intake::pause_overflow_checks_the_actual_bson_id
    }

    pub fn check_roster_step(rows: usize) {
        let satisfied = roster_step(false, rows, 32);
        let waiting = roster_step(true, rows, 32);
        let short = roster_step(true, 31, 32);
        let full = roster_step(true, 32, 32);
        let ghost exact = satisfied is Complete && short is Conflict && full is ReadNext
            && (if rows < 32 { waiting is Conflict } else { waiting is ReadNext });
        assert(exact); // checks roster_step_rule with pause_store_intake_client::check_roster_step in pause_store_intake::pause_roster_rejects_a_short_page_with_pending_profiles
    }
}
