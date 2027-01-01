use cma_core_store::sandbox_storage::failed_admission::rules::*;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {
    pub fn linked_failed_admission_history(sandbox: &str) {
        let query = failed_admission_history(sandbox);
        let named = failed_admission_history("sbx_fixture");
        let ghost exact = query.sandbox@ == sandbox@ && named.sandbox@ == "sbx_fixture"@
            && query.sandbox_field@ == "sandbox_id"@
            && query.kind_field@ == "record.kind.type"@ && query.membership@ == "$in"@
            && query.sequence_field@ == "seq"@
            && query.sequence_order == -1 && query.limit == 3
            && query.boundaries@[0]@ == "status_changed"@
            && query.boundaries@[1]@ == "runtime_recovery_admitted"@
            && query.boundaries@[2]@ == "revived"@ && query.boundaries@[3]@ == "rotated"@;
        assert(exact); // checks failed_admission_history_rule with failed_admission_client::linked_failed_admission_history in failed_admission::failed_admission_reads_the_latest_three_boundaries
    }

    pub fn linked_applied_admission_receipt(sandbox: &str, at: &str) {
        let pause = applied_admission_receipt(sandbox, SandboxStatus::Pausing, at);
        let revive = applied_admission_receipt(sandbox, SandboxStatus::Reviving, at);
        let retire = applied_admission_receipt(sandbox, SandboxStatus::Retiring, at);
        let rotate = applied_admission_receipt("sbx_fixture", SandboxStatus::Rotating, "now");
        let ghost exact =
            (&pause matches Some(row) && row.sandbox@ == sandbox@ && row.at@ == at@
                && row.sandbox_field@ == "sandbox_id"@ && row.queued_field@ == "queued"@
                && row.command_field@ == "record.envelope.command"@
                && row.status_field@ == "record.status.status"@
                && row.disposition_field@ == "record.status.disposition"@
                && row.time_field@ == "record.status.at"@
                && row.command@ == "pause"@ && row.limit == 2
                && !row.queued && row.status@ == "applied"@ && row.disposition@ == "scheduled"@)
            && (&revive matches Some(row) && row.command@ == "revive"@)
            && (&retire matches Some(row) && row.command@ == "retire"@)
            && (rotate is None);
        assert(exact); // checks applied_admission_receipt_rule with failed_admission_client::linked_applied_admission_receipt in failed_admission::applied_receipt_is_bound_to_its_sandbox_command_and_time
    }

    pub fn linked_executing_receipt_lookup(ids: Vec<&str>, max_page: u16) {
        let ghost original = ids@;
        let query = executing_receipt_lookup(ids, max_page);
        let missing = executing_receipt_lookup(Vec::new(), 200);
        let mut requests = Vec::new();
        requests.push("scmd_b");
        requests.push("scmd_a");
        requests.push("scmd_b");
        let selected = executing_receipt_lookup(requests, u16::MAX);
        let ghost expected = (query is None) == (original.len() == 0)
            && (&query matches Some(plan) ==> plan.ids@ == original
                && plan.field@ == "_id"@ && plan.set_operator@ == "$in"@ && plan.batch_size as int == max_page as int + 1);
        let ghost concrete = &selected matches Some(plan)
            && plan.ids@.len() == 3 && plan.ids@[0]@ == "scmd_b"@ && plan.ids@[1]@ == "scmd_a"@
            && plan.ids@[2]@ == "scmd_b"@ && plan.batch_size == 65_536;
        assert(expected && concrete && missing is None); // checks executing_receipt_lookup_rule with failed_admission_client::linked_executing_receipt_lookup in failed_admission::executing_receipt_lookup_preserves_order_and_page_allowance
    }

    pub fn linked_failed_admission_snapshot(requested: &u32, current: u32) {
        let actual = matches_failed_admission_snapshot(Some(current), requested,
            |row: u32| -> (decoded: Result<u32, u32>) ensures decoded == Ok(row), { Ok(row) },
            |stored: &u32, target: &u32| -> (result: bool)
                ensures result == (*stored == *target), { *stored == *target });
        let missing = matches_failed_admission_snapshot(None, requested,
            |row: u32| -> (decoded: Result<u32, u32>) requires false, ensures decoded == Ok(row), { Ok(row) },
            |stored: &u32, target: &u32| -> (result: bool)
                requires false, ensures result == (*stored == *target), { *stored == *target });
        let failed = matches_failed_admission_snapshot(Some(17u32), requested,
            |row: u32| -> (decoded: Result<u32, u32>) ensures decoded == Err(row), { Err(row) },
            |stored: &u32, target: &u32| -> (result: bool)
                requires false, ensures result == (*stored == *target), { *stored == *target });
        assert(actual == Ok(current == *requested) && missing == Ok(false) && failed == Err(17)); // checks failed_admission_snapshot_rule with failed_admission_client::linked_failed_admission_snapshot in failed_admission::snapshot_admission_preserves_the_current_row_and_decoder_error
    }

    /// The same row has one result, an error included.
    proof fn a_snapshot_has_one_result<T, S, E, D: FnOnce(T) -> Result<S, E>, C: FnOnce(&S, &S) -> bool>(
        row: Option<T>, requested: &S, decode: D, same: C, one: Result<bool, E>, other: Result<bool, E>,
    )
        requires
            row matches Some(value) ==> one_snapshot_reading(decode, value),
            forall |value: T, decoded: S| row == Some(value) && #[trigger] decode.ensures((value,), Ok(decoded))
                ==> one_snapshot_answer(same, decoded, requested),
            failed_admission_snapshot_rule(row, requested, decode, same, one),
            failed_admission_snapshot_rule(row, requested, decode, same, other),
        ensures
            one == other,
    {
    }
}
