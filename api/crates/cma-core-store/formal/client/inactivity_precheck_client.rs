use cma_core_store::sandbox_storage::inactivity_precheck::rules::{
    decode_pause_row, fast_ineligible, fast_ineligible_for_cause, pause_lookup, pause_read_row, pause_status, unpinned_pause,
    DesktopFence, PauseSnapshot, PauseStatus,
};
use cma_sandbox_domain::{pause::InactivityPauseCause, status::SandboxStatus};
use cma_core_store::sandbox_storage::inactivity_precheck::rules::{decode_pause_row_rule, unpinned_row_decodes};
use vstd::prelude::*;

verus! {
    pub fn linked_unpinned_pause(revision: Option<u64>) {
        let actual = unpinned_pause(revision);
        let unpinned = unpinned_pause(None);
        let pinned = unpinned_pause(Some(0));
        assert((actual == (revision is None)) && unpinned && !pinned); // checks unpinned_pause_rule with inactivity_precheck_client::linked_unpinned_pause in inactivity_precheck::a_pinned_policy_defers_the_precheck
    }

    pub fn linked_pause_lookup(revision: Option<u64>, requested: &str) {
        let actual = pause_lookup(revision, requested);
        let pinned = pause_lookup(Some(0), "sandbox");
        let lookup = pause_lookup(None, "lookup");
        let ghost exact =
            ((actual is None) <==> (revision is Some))
            && (actual matches Some((field, id)) ==> field@ == "_id"@ && id@ == requested@)
            && pinned is None
            && (lookup matches Some((field, id)) && field@ == "_id"@ && id@ == "lookup"@);
        assert(exact); // checks pause_lookup_rule with inactivity_precheck_client::linked_pause_lookup in inactivity_precheck::lookup_preserves_the_requested_id_only_when_unpinned
    }

    pub fn linked_pause_read_row(observed: Result<Option<u32>, u8>) {
        let actual = pause_read_row(observed);
        let read = pause_read_row(Ok::<_, u8>(Some(19u32)));
        let missing = pause_read_row::<u32, u8>(Ok(None));
        let failed = pause_read_row::<u32, u8>(Err(3));
        let ghost exact =
            (actual matches Some(row) ==> observed == Ok(Some(row)))
            && ((actual is None) <==> !(observed matches Ok(Some(_))))
            && read == Some(19) && missing is None && failed is None;
        assert(exact); // checks pause_read_row_rule with inactivity_precheck_client::linked_pause_read_row in inactivity_precheck::only_a_present_successful_read_supplies_a_document
    }

    pub fn linked_decode_pause_row(value: u32) {
        let decoded = decode_pause_row(None, value,
            |input: u32| -> (output: Result<u32, u32>) ensures output == Ok(input), { Ok(input) });
        let literal = decode_pause_row(None, 19u32,
            |input: u32| -> (output: Result<u32, u32>) ensures output == Ok(input), { Ok(input) });
        let invalid = decode_pause_row(None, 23u32,
            |input: u32| -> (output: Result<u32, u32>) ensures output == Err(input), { Err(input) });
        let pinned = decode_pause_row(Some(0), value,
            |input: u32| -> (output: Result<u32, u32>) requires false, ensures output == Ok(input), { Ok(input) });
        assert(decoded == Some(value) && literal == Some(19) && invalid is None && pinned is None); // checks decode_pause_row_rule with inactivity_precheck_client::linked_decode_pause_row in inactivity_precheck::a_pinned_revision_skips_decoding_and_an_invalid_row_falls_through
    }

    pub fn linked_pause_status(status: SandboxStatus) {
        let class = pause_status(status);
        let active = pause_status(SandboxStatus::Active);
        let pausing = pause_status(SandboxStatus::Pausing);
        let retired = pause_status(SandboxStatus::Retired);
        let ghost exact = ((class is Active) <==> (status is Active))
            && ((class is Pausing) <==> (status is Pausing))
            && active is Active && pausing is Pausing && retired is Other;
        assert(exact); // checks pause_status_rule with inactivity_precheck_client::linked_pause_status in inactivity_precheck::only_active_and_pausing_have_dedicated_status_classes
    }

    pub fn linked_fast_ineligible(
        requested: &str, honours: bool, row: PauseSnapshot,
    ) {
        let selected = row.sandbox_id;
        let accepted = fast_ineligible(requested, honours, row);
        let keep_alive = fast_ineligible("sandbox", true, PauseSnapshot {
            sandbox_id: "sandbox", status: PauseStatus::Active, always_on: Some(true),
            last_seq: None, desktop_fence: DesktopFence::Other,
        });
        let no_keep_alive = fast_ineligible("sandbox", false, PauseSnapshot {
            sandbox_id: "sandbox", status: PauseStatus::Active, always_on: Some(true),
            last_seq: Some(1), desktop_fence: DesktopFence::Absent,
        });
        let opt_out = fast_ineligible("sandbox", true, PauseSnapshot {
            sandbox_id: "sandbox", status: PauseStatus::Active, always_on: Some(false),
            last_seq: Some(1), desktop_fence: DesktopFence::Absent,
        });
        let paused = fast_ineligible("sandbox", false, PauseSnapshot {
            sandbox_id: "sandbox", status: PauseStatus::Other, always_on: None,
            last_seq: Some(0), desktop_fence: DesktopFence::Integer(0),
        });
        let corrupt = fast_ineligible("sandbox", false, PauseSnapshot {
            sandbox_id: "sandbox", status: PauseStatus::Other, always_on: None,
            last_seq: Some(0), desktop_fence: DesktopFence::Integer(-1),
        });
        let ghost exact_result =
            (accepted ==> selected@ == requested@)
            && keep_alive && !no_keep_alive && !opt_out && paused && !corrupt;
        assert(exact_result); // checks fast_ineligible_rule with inactivity_precheck_client::linked_fast_ineligible in inactivity_precheck::distinguishes_keep_alive_from_other_maintenance_evidence
    }

    pub fn linked_pause_cause(requested: &str, cause: InactivityPauseCause, row: PauseSnapshot) {
        let ghost active_override = row.sandbox_id@ == requested@ && row.status is Active
            && row.always_on == Some(true);
        let actual = fast_ineligible_for_cause(requested, cause, row);
        let operator = fast_ineligible_for_cause("sandbox", InactivityPauseCause::OperatorInactivity,
            PauseSnapshot { sandbox_id: "sandbox", status: PauseStatus::Active, always_on: Some(true),
                last_seq: None, desktop_fence: DesktopFence::Other });
        let spend_stop = fast_ineligible_for_cause("sandbox", InactivityPauseCause::PlatformSpendStop,
            PauseSnapshot { sandbox_id: "sandbox", status: PauseStatus::Active, always_on: Some(true),
                last_seq: Some(19), desktop_fence: DesktopFence::Absent });
        let ghost exact = (active_override ==> (actual <==> !(cause is PlatformSpendStop)))
            && operator && !spend_stop;
        assert(exact); // checks pause_cause_rule with inactivity_precheck_client::linked_pause_cause in inactivity_precheck::only_spend_stop_bypasses_the_explicit_keep_alive_override
    }

    /// The same row has one result.
    proof fn a_pause_row_has_one_reading<T, S, E, F: FnOnce(T) -> Result<S, E>>(
        revision: Option<u64>, document: T, decode: F, one: Option<S>, other: Option<S>,
    )
        requires
            unpinned_row_decodes(revision, document, decode),
            decode_pause_row_rule(revision, document, decode, one),
            decode_pause_row_rule(revision, document, decode, other),
        ensures
            one == other,
    {
    }
}
