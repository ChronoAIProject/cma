use cma_core_store::sandbox_storage::operation_readback::rules::*;
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use vstd::prelude::*;

verus! {
    pub fn linked_held_observation_projection(phase: OpExecPhase) {
        let create = held_observation_includes_binding(MajorOpKind::ProvisionSandbox, phase);
        let prepared = held_observation_includes_binding(MajorOpKind::ClaimPreparedSandbox, phase);
        let revive = held_observation_includes_binding(MajorOpKind::ReviveSandbox, phase);
        let update = held_observation_includes_binding(MajorOpKind::UpdateSandboxImage, phase);
        let ghost expected = create && prepared && (revive == (phase is Executing)) && !update;
        assert(expected); // checks held_observation_projection_rule with operation_readback_client::linked_held_observation_projection in operation_readback::held_observation_only_projects_binding_for_create_and_executing_revive
    }

    pub fn linked_admitted_numeric_value(input: i64) {
        let attempt = admitted_numeric_value(AdmittedNumericField::Integer(input), AdmittedNumber::Attempt);
        let missing = admitted_numeric_value(AdmittedNumericField::Missing, AdmittedNumber::Attempt);
        let required = admitted_numeric_value(AdmittedNumericField::Missing, AdmittedNumber::Required);
        let other = admitted_numeric_value(AdmittedNumericField::Other, AdmittedNumber::Attempt);
        let edge = admitted_numeric_value(AdmittedNumericField::Integer(4294967295), AdmittedNumber::Attempt);
        let ghost bounded = if 0 <= input as int <= u32::MAX as int {
            attempt matches Some(value) && value as int == input as int
        } else {
            attempt is None
        };
        let ghost exact = bounded && missing == Some(0u64) && required is None && other is None
            && edge == Some(4294967295u64);
        assert(exact); // checks admitted_numeric_value_rule with operation_readback_client::linked_admitted_numeric_value in operation_readback::admitted_numeric_fields_preserve_only_the_legacy_attempt_default
    }

    pub fn linked_admitted_status_read(status: &str, error: u8) {
        let observed = read_admitted_status(Ok(status), || -> (expected: Result<&'static str, u8>)
            ensures expected matches Ok(value) && value@ == "reviving"@,
        { Ok("reviving") });
        let malformed = read_admitted_status(Err(error), || -> (expected: Result<&'static str, u8>)
            requires false,
            ensures expected matches Ok(value) && value@ == "reviving"@,
        { Ok("reviving") });
        let rejected = read_admitted_status(Ok("reviving"), || -> (expected: Result<&'static str, u8>)
            ensures expected == Err(19u8),
        { Err(19u8) });
        let ghost exact = observed == Ok(status@ == "reviving"@)
            && malformed == Err(error) && rejected == Err(19u8);
        assert(exact); // checks admitted_status_read_rule with operation_readback_client::linked_admitted_status_read in operation_readback::admitted_status_preserves_observation_and_decoder_error_order
    }

    pub fn linked_admitted_owner_epoch(epoch: u64) {
        let revive = admitted_owner_epoch(MajorOpKind::ReviveSandbox,
            || -> (value: Result<Option<i64>, u8>) ensures value == Ok(None) { Ok(None) },
            || -> (value: Result<u64, u8>) requires false, ensures value == Ok(8u64) { Ok(8u64) });
        let image = admitted_owner_epoch(MajorOpKind::UpdateSandboxImage,
            || -> (value: Result<Option<i64>, u8>) ensures value == Ok(Some(-1i64)) { Ok(Some(-1i64)) },
            || -> (value: Result<u64, u8>) requires false, ensures value == Ok(8u64) { Ok(8u64) });
        let pause = admitted_owner_epoch(MajorOpKind::PauseSandbox,
            || -> (value: Result<Option<i64>, u8>) requires false, ensures value == Ok(None) { Ok(None) },
            || -> (value: Result<u64, u8>) ensures value == Ok(epoch) { Ok(epoch) });
        let error = admitted_owner_epoch(MajorOpKind::ReviveSandbox,
            || -> (value: Result<Option<i64>, u8>) ensures value == Err(31u8) { Err(31u8) },
            || -> (value: Result<u64, u8>) requires false, ensures value == Ok(epoch) { Ok(epoch) });
        let ghost exact = revive == Ok(0u64) && image == Ok(u64::MAX)
            && pause == Ok(epoch) && error == Err(31u8);
        assert(exact); // checks admitted_owner_epoch_rule with operation_readback_client::linked_admitted_owner_epoch in operation_readback::admitted_epoch_chooses_only_the_operation_kinds_own_decoder
    }

    pub fn linked_admitted_shard_match(requested: u16, sandbox: u16) {
        let actual = admitted_shard_matches(requested, sandbox);
        let same = admitted_shard_matches(7, 7);
        let wrong = admitted_shard_matches(7, 19);
        assert(actual == (requested == sandbox) && same && !wrong); // checks admitted_shard_match_rule with operation_readback_client::linked_admitted_shard_match in operation_readback::admitted_clock_stays_with_the_original_operation
    }

    pub fn linked_admitted_clock_read(operation: u32, now: i64, first_error: u8) {
        let applied = read_admitted_with_clock(Ok(operation), || -> (sample: Result<i64, u8>)
            ensures sample == Ok(now),
        { Ok(now) });
        let refused = read_admitted_with_clock::<u32, u8>(Err(first_error), || -> (sample: Result<i64, u8>)
            requires false,
            ensures sample == Ok(now),
        { Ok(now) });
        let unavailable = read_admitted_with_clock(Ok(operation), || -> (sample: Result<i64, u8>)
            ensures sample == Err(24u8),
        { Err(24u8) });
        let ghost exact = applied == Ok((operation, now)) && refused == Err(first_error)
            && unavailable == Err(24u8);
        assert(exact); // checks admitted_clock_read_rule with operation_readback_client::linked_admitted_clock_read in operation_readback::admitted_clock_stays_with_the_original_operation
    }

    pub fn linked_admitted_query(id: &str, shard: u16) {
        let query = admitted_query(id, shard);
        let literal = admitted_query("sbx_persisted", 65535);
        assert(query.id.1@ == id@ && query.shard.1 as int == shard as int);
        let ghost exact = literal.id.1@ == "sbx_persisted"@ && literal.shard.1 == 65535
            && query.status.1@[0]@ == "provisioning"@
            && query.status.1@[3]@ == "rotating"@
            && query.phase.1@[1]@ == "fencing_rollback"@
            && query.phase.1@[1]@ != "completed"@
            && query.retry.2@ == "$lte"@;
        assert(exact); // checks admitted_query_rule with operation_readback_client::linked_admitted_query in operation_readback::admitted_filter_keeps_the_original_custody_and_retry_boundary
    }

    fn a_vague_read_is_no_answer() {
        let text = || -> (r: Result<&'static str, u8>) ensures r is Ok || r is Err { Err(1) };
        assert(text.ensures((), Err::<&'static str, u8>(1)) && text.ensures((), Err::<&'static str, u8>(2)));
        assert(!single_status_text_answer(text));
        let unread = read_admitted_status(Err(3u8), text);
        assert(unread == Err::<bool, u8>(3));
        let retained = || -> (r: Result<Option<i64>, u8>) ensures r is Ok || r is Err { Ok(None) };
        assert(retained.ensures((), Ok::<Option<i64>, u8>(None)) && retained.ensures((), Ok::<Option<i64>, u8>(Some(1i64))));
        assert(!single_retained_epoch_answer(retained));
        let required = || -> (r: Result<u64, u8>) ensures r is Ok || r is Err { Ok(1) };
        assert(required.ensures((), Ok::<u64, u8>(1)) && required.ensures((), Ok::<u64, u8>(2)));
        assert(!single_required_epoch_answer(required));
        let clock = || -> (r: Result<i64, u8>) ensures r is Ok || r is Err { Ok(1) };
        assert(clock.ensures((), Ok::<i64, u8>(1)) && clock.ensures((), Ok::<i64, u8>(2)));
        assert(!single_clock_sample_answer(clock));
        let untimed = read_admitted_with_clock::<u32, u8>(Err(3), clock);
        assert(untimed == Err::<(u32, i64), u8>(3));
    }

    /// The same row has one answer, an error included.
    proof fn an_admitted_status_has_one_answer<E, F: FnOnce() -> Result<&'static str, E>>(
        observed: Result<&str, E>, expected: F, one: Result<bool, E>, other: Result<bool, E>,
    )
        requires
            observed is Ok ==> single_status_text_answer(expected),
            admitted_status_read_rule(observed, expected, one),
            admitted_status_read_rule(observed, expected, other),
        ensures
            one == other,
    {
    }

    /// The same operation has one epoch or one error.
    proof fn an_admitted_epoch_has_one_answer<E, P: FnOnce() -> Result<Option<i64>, E>, Q: FnOnce() -> Result<u64, E>>(
        kind: MajorOpKind, retained: P, required: Q, one: Result<u64, E>, other: Result<u64, E>,
    )
        requires
            (kind is ReviveSandbox || kind is UpdateSandboxImage) ==> single_retained_epoch_answer(retained),
        !(kind is ReviveSandbox || kind is UpdateSandboxImage) ==> single_required_epoch_answer(required),
            admitted_owner_epoch_rule(kind, retained, required, one),
            admitted_owner_epoch_rule(kind, retained, required, other),
        ensures
            one == other,
    {
    }

    /// The same operation has one sampled time or one error.
    proof fn an_admitted_clock_has_one_answer<O, E, F: FnOnce() -> Result<i64, E>>(
        operation: Result<O, E>, clock: F, one: Result<(O, i64), E>, other: Result<(O, i64), E>,
    )
        requires
            operation is Ok ==> single_clock_sample_answer(clock),
            admitted_clock_read_rule(operation, clock, one),
            admitted_clock_read_rule(operation, clock, other),
        ensures
            one == other,
    {
    }
}
