use cma_core_store::sandbox_control_storage::records::rules::{control_index_agrees, control_ledger_index_plan, ControlIndexKeys, IndexValue};
use vstd::prelude::*;

verus! {
    pub fn linked_control_indexes(actual: i64, intended: i64) {
        let projected =
            control_index_agrees("revision", IndexValue::Signed(actual), IndexValue::Signed(intended));
        let accepted = control_index_agrees("sandbox_id", IndexValue::Text("sandbox-a"), IndexValue::Text("sandbox-a"));
        let foreign = control_index_agrees("sandbox_id", IndexValue::Text("sandbox-b"), IndexValue::Text("sandbox-a"));
        let wrong_width = control_index_agrees("revision", IndexValue::Unusable, IndexValue::Signed(1));
        let record = control_index_agrees("record", IndexValue::Unusable, IndexValue::Unusable);
        assert(projected == (actual == intended) && accepted && !foreign && !wrong_width && record); // checks control_index_agrees_rule with control_records_client::linked_control_indexes in control_records::control_indexes_keep_exact_identity_and_bson_types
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
}
