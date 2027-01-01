use cma_core_store::sandbox_control_storage::records::rules::{control_index_agrees, control_ledger_index_plan, control_record_index_plan, every_control_index_agrees, indexed_control_read, validated_control_write, ControlIndexKeys, IndexValue, IndexedField};
use cma_core_store::sandbox_control_storage::records::rules::{control_read_answers, control_write_answers, indexed_control_read_rule, indexed_field_agrees, validated_control_write_rule};
use vstd::prelude::*;

verus! {
    pub fn linked_validated_control_write(record: u64) {
        let result = validated_control_write(&record,
            |value: &u64| -> (verdict: Result<(), u32>)
                ensures verdict == if *value == 0 { Err(1) } else { Ok(()) },
            { if *value == 0 { Err(1) } else { Ok(()) } },
            |value: &u64| -> (document: Result<u64, u32>)
                ensures document == if *value == 2 { Err(3) } else { Ok(*value) },
            { if *value == 2 { Err(3) } else { Ok(*value) } });
        let refused = validated_control_write(&record,
            |value: &u64| -> (verdict: Result<(), u32>) ensures verdict == Err(5), { Err(5) },
            |value: &u64| -> (document: Result<u64, u32>) requires false, { Ok(*value) });
        let ghost exact = refused == Err(5) && (record == 0 ==> result == Err(1))
            && (record == 2 ==> result == Err(3))
            && (record != 0 && record != 2 ==> result == Ok(record));
        assert(exact); // checks validated_control_write_rule with control_records_client::linked_validated_control_write in control_records::record_write_validates_before_encoding_the_same_row
    }

    pub fn linked_indexed_control_read(record: u64) {
        let checked = indexed_control_read(Ok::<_, u32>(record),
            |value: &u64| -> (verdict: Result<bool, u32>) ensures verdict == Ok(*value == 17),
            { Ok(*value == 17) },
            1);
        let decode_error = indexed_control_read(Err::<u64, _>(2u32),
            |value: &u64| -> (verdict: Result<bool, u32>) requires false, ensures verdict == Err(3),
            { Err(3) },
            1);
        let projection_error = indexed_control_read(Ok::<_, u32>(17u64),
            |value: &u64| -> (verdict: Result<bool, u32>) ensures verdict == Err(4),
            { Err(4) },
            1);
        let ghost exact = (record == 17 ==> checked == Ok(record))
            && (record != 17 ==> checked == Err(1))
            && decode_error == Err(2) && projection_error == Err(4);
        assert(exact); // checks indexed_control_read_rule with control_records_client::linked_indexed_control_read in control_records::record_readback_preserves_refusal_order_and_exact_row
    }

    pub fn linked_control_indexes(actual: i64, intended: i64) {
        let projected =
            control_index_agrees("revision", IndexValue::Signed(actual), IndexValue::Signed(intended));
        let accepted = control_index_agrees("sandbox_id", IndexValue::Text("sandbox-a"), IndexValue::Text("sandbox-a"));
        let foreign = control_index_agrees("sandbox_id", IndexValue::Text("sandbox-b"), IndexValue::Text("sandbox-a"));
        let wrong_width = control_index_agrees("revision", IndexValue::Unusable, IndexValue::Signed(1));
        let record = control_index_agrees("record", IndexValue::Unusable, IndexValue::Unusable);
        assert(projected == (actual == intended) && accepted && !foreign && !wrong_width && record); // checks control_index_agrees_rule with control_records_client::linked_control_indexes in control_records::control_indexes_keep_exact_identity_and_bson_types
    }

    pub fn every_indexed_field_is_compared(stored: i64, decoded: i64)
        requires stored != decoded,
    {
        proof { reveal_strlit("record"); reveal_strlit("revision"); assert("record"@.len() != "revision"@.len()); }
        let (same, other) = (IndexValue::Signed(decoded), IndexValue::Signed(stored));
        let none: &[IndexedField<'_>] = &[];
        let one: &[IndexedField<'_>] = &[IndexedField { key: "revision", observed: same, expected: same }];
        let foreign: &[IndexedField<'_>] = &[IndexedField { key: "revision", observed: other, expected: same }];
        let first: &[IndexedField<'_>] = &[IndexedField { key: "revision", observed: other, expected: same }, IndexedField { key: "record", observed: IndexValue::Unusable, expected: IndexValue::Unusable }];
        let last: &[IndexedField<'_>] = &[IndexedField { key: "record", observed: IndexValue::Unusable, expected: IndexValue::Unusable }, IndexedField { key: "revision", observed: other, expected: same }];
        let (empty, single, refused) = (every_control_index_agrees(none), every_control_index_agrees(one), every_control_index_agrees(foreign));
        let (leading, closing) = (every_control_index_agrees(first), every_control_index_agrees(last));
        assert(!indexed_field_agrees(foreign@[0]) && !indexed_field_agrees(first@[0]) && !indexed_field_agrees(last@[1]));
        assert(empty && single && !refused && !leading && !closing); // checks every_control_index_rule with control_records_client::every_indexed_field_is_compared in control_records::control_document_keeps_the_validated_record_and_its_indexed_copies
    }

    pub fn linked_control_ledger_index_plan() {
        let plan = control_ledger_index_plan();
        let ghost observed = plan@[0];
        let ghost idempotency = plan@[1];
        let ghost discovery = plan@[2];
        let ghost history = plan@[3];
        let ghost pending = plan@[4];
        let ghost exact =
            observed.name@ == "sandbox_control_observations"@
            && (observed.keys matches ControlIndexKeys::Triple(first, second, third)
                && first@ == "queued"@ && second@ == "record.admitted_at"@ && third@ == "queue_deadline"@)
            && observed.direction == 1 && !observed.unique && observed.partial is None
            && idempotency.name@ == "sandbox_control_idempotency"@
            && (idempotency.keys matches ControlIndexKeys::Pair(first, second) && first@ == "scope"@ && second@ == "key_sha256"@) && idempotency.direction == 1
            && idempotency.unique && idempotency.partial is None
            && discovery.name@ == "sandbox_control_discovery"@
            && (discovery.keys matches ControlIndexKeys::Pair(first, second) && first@ == "queued"@ && second@ == "_id"@) && discovery.direction == 1
            && !discovery.unique && discovery.partial is None
            && history.name@ == "sandbox_control_applied_history"@
            && (history.keys matches ControlIndexKeys::Pair(first, second) && first@ == "sandbox_id"@ && second@ == "record.status.at"@) && history.direction == 1 && !history.unique
            && (history.partial matches Some((field, value)) && field@ == "queued"@ && !value)
            && pending.name@ == "sandbox_control_pending"@
            && (pending.keys matches ControlIndexKeys::Single(field) && field@ == "sandbox_id"@)
            && pending.direction == 1 && pending.unique
            && (pending.partial matches Some((field, value)) && field@ == "queued"@ && value);
        assert(exact); // checks control_ledger_index_plan_rule with control_records_client::linked_control_ledger_index_plan in control_records::pending_custody_uses_a_unique_sandbox_index_only_while_queued
    }

    pub fn linked_control_record_index_plan(command: &str, sandbox: &str, scope: &str, deadline: &str) {
        let plan = control_record_index_plan(command, 1, sandbox, scope, "digest", false, 2, deadline);
        let ghost exact =
            plan.id.0@ == "_id"@ && plan.id.1@ == command@
            && plan.schema.0@ == "document_schema_version"@ && plan.schema.1 == 1
            && plan.sandbox.0@ == "sandbox_id"@ && plan.sandbox.1@ == sandbox@
            && plan.scope.0@ == "scope"@ && plan.scope.1@ == scope@
            && plan.key.0@ == "key_sha256"@ && plan.key.1@ == "digest"@
            && plan.queued.0@ == "queued"@ && !plan.queued.1
            && plan.revision.0@ == "revision"@ && plan.revision.1 == 2
            && plan.deadline.0@ == "queue_deadline"@ && plan.deadline.1@ == deadline@
            && plan.record@ == "record"@;
        assert(exact); // checks control_record_index_plan_rule with control_records_client::linked_control_record_index_plan in control_records::command_record_projection_keeps_exact_indexed_values
    }

    /// The same record has one result, an error included.
    proof fn a_control_write_has_one_result<T, D, E, V: FnOnce(&T) -> Result<(), E>, F: FnOnce(&T) -> Result<D, E>>(
        record: &T, validate: V, encode: F, one: Result<D, E>, other: Result<D, E>,
    )
        requires
            control_write_answers(record, validate, encode),
            validated_control_write_rule(record, validate, encode, one),
            validated_control_write_rule(record, validate, encode, other),
        ensures
            one == other,
    {
    }

    /// The same decoded record has one result, an error included.
    proof fn a_control_read_has_one_result<T, E, F: FnOnce(&T) -> Result<bool, E>>(
        decoded: Result<T, E>, compare: F, mismatch: E, one: Result<T, E>, other: Result<T, E>,
    )
        requires
            control_read_answers(decoded, compare),
            indexed_control_read_rule(decoded, compare, mismatch, one),
            indexed_control_read_rule(decoded, compare, mismatch, other),
        ensures
            one == other,
    {
    }
}
