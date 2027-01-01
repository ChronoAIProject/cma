verus! {
    /// The record is validated once. Only a valid one is encoded, with one result.
    #[verifier::prophetic]
    pub open spec fn control_write_answers<T, D, E, V: FnOnce(&T) -> Result<(), E>, F: FnOnce(&T) -> Result<D, E>>(
        record: &T, validate: V, encode: F,
    ) -> bool {
        &&& crate::rules::answers_one_result_to(validate, record)
        &&& forall |checked: Result<(), E>| #[trigger] validate.ensures((record,), checked) && checked is Ok
            ==> crate::rules::answers_one_result_to(encode, record)
    }

    #[verifier::prophetic]
    pub open spec fn validated_control_write_rule<
        T, D, E, V: FnOnce(&T) -> Result<(), E>, F: FnOnce(&T) -> Result<D, E>,
    >(record: &T, validate: V, encode: F, result: Result<D, E>) -> bool {
        exists |validation: Result<(), E>| #[trigger] validate.ensures((record,), validation)
            && match validation {
                Err(error) => result == Err(error),
                Ok(()) => encode.ensures((record,), result),
            }
    }

    /// Only a decoded record is compared. The comparison has one result, an error included.
    #[verifier::prophetic]
    pub open spec fn control_read_answers<T, E, F: FnOnce(&T) -> Result<bool, E>>(decoded: Result<T, E>, compare: F) -> bool {
        decoded matches Ok(record) ==> crate::rules::answers_one_result_to(compare, &record)
    }

    #[verifier::prophetic]
    pub open spec fn indexed_control_read_rule<T, E, F: FnOnce(&T) -> Result<bool, E>>(
        decoded: Result<T, E>, compare: F, mismatch: E, result: Result<T, E>,
    ) -> bool {
        match decoded {
            Err(error) => result == Err(error),
            Ok(record) => exists |observed: Result<bool, E>| #[trigger] compare.ensures((&record,), observed)
                && match observed {
                    Err(error) => result == Err(error),
                    Ok(false) => result == Err(mismatch),
                    Ok(true) => result == Ok(record),
                },
        }
    }

    pub open spec fn control_index_agrees_rule(
        key: &str, observed: IndexValue<'_>, expected: IndexValue<'_>, agrees: bool,
    ) -> bool {
        agrees == (
            key@ == "record"@
            || (observed matches IndexValue::Text(text)
                && expected matches IndexValue::Text(wanted) && text@ == wanted@)
            || (observed matches IndexValue::Signed(number)
                && expected == IndexValue::Signed(number))
            || (observed matches IndexValue::Flag(flag)
                && expected == IndexValue::Flag(flag))
        )
    }

    pub open spec fn indexed_field_agrees(field: IndexedField<'_>) -> bool {
        control_index_agrees_rule(field.key, field.observed, field.expected, true)
    }

    pub open spec fn every_control_index_rule(fields: &[IndexedField<'_>], agree: bool) -> bool {
        agree <==> forall |i: int| 0 <= i < fields@.len() ==> indexed_field_agrees(#[trigger] fields@[i])
    }

    pub open spec fn control_ledger_index_plan_rule(plan: [ControlLedgerIndex; 5]) -> bool {
        let observed = plan@[0];
        let idempotency = plan@[1];
        let discovery = plan@[2];
        let history = plan@[3];
        let pending = plan@[4];
        &&& observed.direction == 1 && idempotency.direction == 1 && discovery.direction == 1
            && history.direction == 1 && pending.direction == 1
        &&& observed.name@ == "sandbox_control_observations"@
        &&& (observed.keys matches ControlIndexKeys::Triple(first, second, third)
            && first@ == "queued"@ && second@ == "record.admitted_at"@ && third@ == "queue_deadline"@)
        &&& !observed.unique && observed.partial is None
        &&& idempotency.name@ == "sandbox_control_idempotency"@
        &&& (idempotency.keys matches ControlIndexKeys::Pair(first, second) && first@ == "scope"@ && second@ == "key_sha256"@)
        &&& idempotency.unique && idempotency.partial is None
        &&& discovery.name@ == "sandbox_control_discovery"@
        &&& (discovery.keys matches ControlIndexKeys::Pair(first, second) && first@ == "queued"@ && second@ == "_id"@)
        &&& !discovery.unique && discovery.partial is None
        &&& history.name@ == "sandbox_control_applied_history"@
        &&& (history.keys matches ControlIndexKeys::Pair(first, second) && first@ == "sandbox_id"@ && second@ == "record.status.at"@)
        &&& !history.unique && (history.partial matches Some((field, flag)) && field@ == "queued"@ && !flag)
        &&& pending.name@ == "sandbox_control_pending"@
        &&& (pending.keys matches ControlIndexKeys::Single(field) && field@ == "sandbox_id"@)
        &&& pending.unique
        &&& pending.partial matches Some((field, flag)) && field@ == "queued"@ && flag
    }

    pub open spec fn control_record_index_plan_rule(
        command: &str, schema: i64, sandbox: &str, scope: &str, key: &str,
        queued: bool, revision: i64, deadline: &str, plan: ControlRecordIndex,
    ) -> bool {
        &&& plan.id.0@ == "_id"@ && plan.id.1@ == command@
        &&& plan.schema.0@ == "document_schema_version"@ && plan.schema.1 == schema
        &&& plan.sandbox.0@ == "sandbox_id"@ && plan.sandbox.1@ == sandbox@
        &&& plan.scope.0@ == "scope"@ && plan.scope.1@ == scope@
        &&& plan.key.0@ == "key_sha256"@ && plan.key.1@ == key@
        &&& plan.queued.0@ == "queued"@ && plan.queued.1 == queued
        &&& plan.revision.0@ == "revision"@ && plan.revision.1 == revision
        &&& plan.deadline.0@ == "queue_deadline"@ && plan.deadline.1@ == deadline@
        &&& plan.record@ == "record"@
    }
}
