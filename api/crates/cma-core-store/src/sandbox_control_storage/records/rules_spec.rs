verus! {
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
}
