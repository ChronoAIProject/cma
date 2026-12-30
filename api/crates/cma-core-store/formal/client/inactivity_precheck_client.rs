use cma_core_store::sandbox_storage::inactivity_precheck::rules::{
    fast_ineligible, unpinned_pause, DesktopFence, PauseSnapshot, PauseStatus,
};
use vstd::prelude::*;

verus! {
    pub fn linked_unpinned_pause(revision: Option<u64>) {
        let actual = unpinned_pause(revision);
        let unpinned = unpinned_pause(None);
        let pinned = unpinned_pause(Some(0));
        assert((actual == (revision is None)) && unpinned && !pinned); // checks unpinned_pause_rule with inactivity_precheck_client::linked_unpinned_pause in inactivity_precheck::a_pinned_policy_defers_the_precheck
    }

    pub fn linked_fast_ineligible(
        requested: &str, revision: Option<u64>, honours: bool, row: PauseSnapshot,
    ) {
        let selected = row.sandbox_id;
        let accepted = fast_ineligible(requested, revision, honours, row);
        let keep_alive = fast_ineligible("sandbox", None, true, PauseSnapshot {
            sandbox_id: "sandbox", status: PauseStatus::Active, always_on: Some(true),
            last_seq: None, desktop_fence: DesktopFence::Other,
        });
        let no_keep_alive = fast_ineligible("sandbox", None, false, PauseSnapshot {
            sandbox_id: "sandbox", status: PauseStatus::Active, always_on: Some(true),
            last_seq: Some(1), desktop_fence: DesktopFence::Absent,
        });
        let opt_out = fast_ineligible("sandbox", None, true, PauseSnapshot {
            sandbox_id: "sandbox", status: PauseStatus::Active, always_on: Some(false),
            last_seq: Some(1), desktop_fence: DesktopFence::Absent,
        });
        let paused = fast_ineligible("sandbox", None, false, PauseSnapshot {
            sandbox_id: "sandbox", status: PauseStatus::Other, always_on: None,
            last_seq: Some(0), desktop_fence: DesktopFence::Integer(0),
        });
        let corrupt = fast_ineligible("sandbox", None, false, PauseSnapshot {
            sandbox_id: "sandbox", status: PauseStatus::Other, always_on: None,
            last_seq: Some(0), desktop_fence: DesktopFence::Integer(-1),
        });
        let ghost exact_result =
            (accepted ==> (revision is None) && selected@ == requested@)
            && keep_alive && !no_keep_alive && !opt_out && paused && !corrupt;
        assert(exact_result); // checks fast_ineligible_rule with inactivity_precheck_client::linked_fast_ineligible in inactivity_precheck::distinguishes_keep_alive_from_other_maintenance_evidence
    }
}
