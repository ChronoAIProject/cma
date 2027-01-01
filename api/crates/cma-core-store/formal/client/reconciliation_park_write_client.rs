use cma_core_store::agent_commands::reconciliation_park::retry_plan::*;
use cma_core_store::agent_commands::reconciliation_park::write_plan::*;
use cma_core_store::agent_commands::reconciliation_reason::Reason;
use vstd::prelude::*;

verus! {
    fn marker(id: &str, source: &str) {
        let revision = 7i64;
        let fallback = -1i64;
        let sequence = 3i64;
        let checked = park_marker(ParkMarkerInput {
            id, source, reason: Reason::StopResponseTurnChanged, command: Some("command"),
            agent: Some("agent"), revision: Some(&revision), fallback_revision: &fallback,
            sequence: Some(&sequence), retained_target_loss: Some(Reason::StopResponseSourceSettled),
        });
        assert(checked.id@ == id@ && checked.source@ == source@ && checked.command@ == "command"@);
        assert(checked.version == 1 && checked.checked && checked.parked && checked.sequence == Some(&sequence) && *checked.revision == 7 && checked.recheck == Some(Reason::StopResponseTurnChanged)); // checks park_marker_result with reconciliation_park_write_client::marker in reconciliation_park::marker_preserves_original_custody
        let deferred = park_marker(ParkMarkerInput {
            id, source, reason: Reason::EvidenceRead, command: None, agent: None,
            revision: None, fallback_revision: &fallback, sequence: None,
            retained_target_loss: Some(Reason::StopResponseSourceSettled),
        });
        assert(!deferred.checked && !deferred.parked && *deferred.revision == -1);
        assert(deferred.recheck == Some(Reason::StopResponseSourceSettled));
    }

    fn clock() {
        let row = 7i64;
        let deferred = park_clock_update(Reason::EvidenceRead, &row);
        assert(deferred.server_time@ == "$$NOW"@ && *deferred.marker == 7 && deferred.retry_minutes == Some(1)); // checks park_clock_update_result with reconciliation_park_write_client::clock in reconciliation_park::park_update_uses_server_time_and_one_minute
        let parked = park_clock_update(Reason::InvalidEvidence, &row);
        assert(parked.retry_minutes.is_none());
    }

    fn exact(row: &i64, id: &i64) {
        let exact = park_exact_snapshot(row, Some(id));
        assert(exact matches Some(value) && value.row == row && value.id == id); // checks park_exact_snapshot_result with reconciliation_park_write_client::exact in reconciliation_park::park_snapshot_and_dispatch_keep_exact_storage_inputs
        let missing = park_exact_snapshot::<i64, i64>(row, None);
        assert(missing.is_none());
    }

    fn dispatch_path() {
        let (record, work, dispatch) = park_dispatch_path();
        assert((record@, work@, dispatch@) == ("record"@, "work"@, "dispatch"@)); // checks park_dispatch_path_result with reconciliation_park_write_client::dispatch_path in reconciliation_park::park_snapshot_and_dispatch_keep_exact_storage_inputs
    }

    fn dispatch_write(id: &i64, dispatch: &i64) {
        let query = park_dispatch_write(Some(id), Some(7), Some("claimed"), dispatch);
        assert(query matches Some(value) && value.command == id && value.revision == 7 && value.status@ == "claimed"@ && value.dispatch == dispatch); // checks park_dispatch_write_result with reconciliation_park_write_client::dispatch_write in reconciliation_park::park_snapshot_and_dispatch_keep_exact_storage_inputs
        let missing = park_dispatch_write(Some(id), None, Some("claimed"), dispatch);
        assert(missing.is_none());
    }

    fn filter() {
        let ordinary = park_filter_mode(None);
        let retained = park_filter_mode(Some(Reason::StopResponseTurnChanged));
        assert(ordinary == ParkFilterMode::CurrentDispatch && retained == ParkFilterMode::ExactRetainedRow); // checks park_filter_mode_result with reconciliation_park_write_client::filter in reconciliation_park::park_exact_filter_keeps_only_the_unchecked_exception
    }

    fn exclude(unchecked: Option<Reason>) {
        let active = park_exclude_active(unchecked);
        assert(active == unchecked.is_none());
        let missing = park_exclude_active(None);
        let exact = park_exclude_active(Some(Reason::StopResponseTurnChanged));
        assert(missing && !exact); // checks park_exclude_active_result with reconciliation_park_write_client::exclude in reconciliation_park::park_exact_filter_keeps_only_the_unchecked_exception
    }

    fn acknowledgment(count: u64) {
        let accepted = park_modified_once(count);
        assert(accepted ==> count == 1);
        let one = park_modified_once(1);
        let zero = park_modified_once(0);
        let two = park_modified_once(2);
        assert(one && !zero && !two); // checks park_modified_once_result with reconciliation_park_write_client::acknowledgment in reconciliation_park::park_write_requires_exactly_one_modification
    }

    fn dependencies(command: &i64, agent: &i64, lane: &i64) {
        let writes = park_write_order(Reason::InvalidEvidence, command, Some(agent), Some(lane));
        assert((writes@[0] matches Some(ParkWrite::FenceAgent(row)) && row == agent) && (writes@[1] matches Some(ParkWrite::FenceLane(row)) && row == lane) && (writes@[2] matches Some(ParkWrite::WriteCommand(row)) && row == command)); // checks park_write_order_result with reconciliation_park_write_client::dependencies in reconciliation_park::permanent_park_fences_agent_then_lane_then_command
        let deferred = park_write_order(Reason::EvidenceRead, command, Some(agent), Some(lane));
        assert(deferred@[0].is_none() && deferred@[1].is_none());
    }

    fn evidence(row: &i64, id: &str) {
        let writes = park_evidence_write_order(row, id);
        assert((writes@[0] matches ParkEvidenceWrite::Fence { row: observed, field } && observed == row && field@ == "command_reconciliation_evidence_fence"@) && (writes@[1] matches ParkEvidenceWrite::Restore { id: selected, field } && selected@ == id@ && field@ == "command_reconciliation_evidence_fence"@)); // checks park_evidence_write_order_result with reconciliation_park_write_client::evidence in reconciliation_park::park_evidence_restores_only_after_fencing_the_exact_row
    }

    fn increment() {
        let (field, amount) = park_dependency_increment();
        assert(field@ == "command_reconciliation_fence"@ && amount == 1); // checks park_dependency_increment_result with reconciliation_park_write_client::increment in reconciliation_park::park_write_requires_exactly_one_modification
    }

    fn malformed() {
        let ordinary = park_malformed_reason(None);
        let retained = park_malformed_reason(Some(Reason::StopResponseRuntimeReplaced));
        assert(ordinary == Reason::MalformedEnvelope && retained == Reason::InvalidEvidence); // checks park_malformed_reason_result with reconciliation_park_write_client::malformed in reconciliation_park::park_keeps_the_retained_reason_on_malformed_rows
    }

    fn confirmation(reason: Reason) {
        let checked = park_confirmation(Some(reason));
        assert(checked matches Some(value) && value.checked && value.retained_reason == reason); // checks park_confirmation_result with reconciliation_park_write_client::confirmation in reconciliation_park::park_keeps_the_retained_reason_on_malformed_rows
        let missing = park_confirmation(None);
        assert(missing.is_none());
    }

    fn readback(command: &str, park: &str) {
        let query = park_readback(command, park);
        assert(query.command@ == command@ && query.park_id@ == park@ && query.seconds == 2); // checks park_readback_result with reconciliation_park_write_client::readback in reconciliation_park::park_readback_binds_both_ids_and_the_causal_limit
    }

    fn retry_eligibility() {
        let eligible = park_retry_eligible(true, false);
        let settled = park_retry_eligible(true, true);
        let deferred = park_retry_eligible(false, false);
        assert(eligible && !settled && !deferred); // checks park_retry_eligible_result with reconciliation_park_write_client::retry_eligibility in reconciliation_park::retry_eligibility_and_reporting_preserve_original_dispositions
    }

    fn retry_identity(command: &i64, dispatch: &i64, agent: &i64) {
        let identity = park_retry_identity(ParkRetryEvidence {
            marker: "park", command, command_revision: 7, dispatch, agent, agent_revision: 9,
            runtime_generation: Some(12),
        });
        assert(identity.0@ == "park"@ && identity.1 == command && identity.2 == 7 && identity.3 == dispatch && identity.4 == agent && identity.5 == 9 && identity.6 == Some(12)); // checks park_retry_identity_result with reconciliation_park_write_client::retry_identity in reconciliation_park::retry_binds_the_exact_displayed_command_and_agent
    }

    fn retry_action(agent: &i64, command: &i64) {
        let display = park_retry_action("token", None, agent, command, None);
        assert(display matches ParkRetryAction::ShowToken(token) && token@ == "token"@);
        proof { reveal_strlit("token"); reveal_strlit("stale"); }
        let stale = park_retry_action("token", Some("stale"), agent, command, None);
        assert(stale is Refuse); // checks park_retry_action_result with reconciliation_park_write_client::retry_action in reconciliation_park::retry_removes_or_retains_only_after_fencing_the_agent
        let requeue = park_retry_action("token", Some("token"), agent, command, Some(Reason::StopResponseTurnChanged));
        assert(requeue matches ParkRetryAction::Requeue { effects }
            && (effects@[0] matches ParkRetryEffect::FenceAgent(row) && row == agent)
            && (effects@[1] matches ParkRetryEffect::UpdateCommand { row, update } && row == command
                && (update matches ParkRetryUpdate::RetainRecheck(reason) && reason == Reason::StopResponseTurnChanged)));
    }

    fn retry_read(receipt: &i64) {
        let inspect = park_retry_without_authority(None, Some(receipt));
        assert(inspect matches ParkRetryRead::Display(value) && value == receipt);
        let retry = park_retry_without_authority(Some("token"), Some(receipt));
        assert(retry is Unchanged); // checks park_retry_read_result with reconciliation_park_write_client::retry_read in reconciliation_park::retry_eligibility_and_reporting_preserve_original_dispositions
        let missing = park_retry_without_authority::<i64>(None, None);
        assert(missing is Missing);
    }

    fn retry_admission() {
        let both = park_retry_admitted(true, false, || -> (r: Result<(), u8>) ensures r == Ok::<(), u8>(()) { Ok(()) });
        let invalid = park_retry_admitted(true, false, || -> (r: Result<(), u8>) ensures r == Err::<(), u8>(1) { Err(1) });
        let settled = park_retry_admitted(true, true, || -> (r: Result<(), u8>) ensures r == Ok::<(), u8>(()) { Ok(()) });
        assert(both && !invalid && !settled); // checks park_retry_admitted_result with reconciliation_park_write_client::retry_admission in reconciliation_park::retry_needs_an_eligible_park_and_then_its_valid_cancellation
    }

    fn a_vague_cancellation_is_no_answer() {
        let vague = || -> (r: Result<(), u8>) ensures r is Ok || r is Err { Ok(()) };
        assert(vague.ensures((), Ok::<(), u8>(())) && vague.ensures((), Err::<(), u8>(1)));
        assert(!single_cancellation_answer(vague));
        let unread = park_retry_admitted(true, true, vague);
        assert(!unread);
    }

    /// The same park with the same cancellation has one answer.
    proof fn a_retry_has_one_answer<E, C: FnOnce() -> Result<(), E>>(
        parked: bool, terminal: bool, cancellation: C, one: bool, other: bool,
    )
        requires
            park_retry_asks(parked, terminal) ==> single_cancellation_answer(cancellation),
            park_retry_admitted_result(parked, terminal, cancellation, one),
            park_retry_admitted_result(parked, terminal, cancellation, other),
        ensures
            one == other,
    {
    }
}
