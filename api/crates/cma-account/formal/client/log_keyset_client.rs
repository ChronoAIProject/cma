use vstd::prelude::*;

verus! {

pub fn frozen_log_carrier_has_the_original_order(collection: &str) {
    use cma_account::log_keyset_policy::log_order;
    let segments = log_order("agent_log_segments");
    let publications = log_order("agent_log_publications");
    let admissions = log_order("agent_log_admissions");
    let evidence = log_order("agent_log_evidence");
    let audits = log_order("agent_log_audits");
    let recovery = log_order("agent_capacity_recovery_work");
    let missing = log_order("agent_log");
    let observed = log_order(collection);
    assert(segments matches Some(order) && order.fields@.len() == 2 && order.fields@[0]@ == "incarnation"@ && order.fields@[1]@ == "ordinal"@ && order.needs_unique_index // checks log_order_rule as log-keyset-order with frozen_log_carrier_has_the_original_order in frozen_log_indexes_keep_their_exact_columns
        && (publications matches Some(order) && order.fields@.len() == 2 && order.fields@[1]@ == "publication_key"@ && order.needs_unique_index)
        && (admissions matches Some(order) && order.fields@.len() == 2 && order.fields@[1]@ == "publication_key"@ && order.needs_unique_index)
        && (evidence matches Some(order) && order.fields@.len() == 3 && order.fields@[2]@ == "_id"@ && !order.needs_unique_index)
        && (audits matches Some(order) && order.fields@.len() == 1 && order.fields@[0]@ == "audit_id"@ && order.needs_unique_index)
        && (recovery matches Some(order) && order.fields@.len() == 2 && order.fields@[0]@ == "format_version"@ && order.fields@[1]@ == "_id"@ && !order.needs_unique_index)
        && missing.is_none()
        && (observed is Some ==> observed->Some_0.prefix@ == "agent_id"@ && observed->Some_0.direction == 1));
}

pub fn log_index_requires_order_and_visibility() {
    use cma_account::log_keyset_policy::{log_index_matches, LogIndex, LogIndexOptions, LogOrder};
    let order = LogOrder { prefix: "agent_id", direction: 1, fields: &["audit_id"], needs_unique_index: true };
    let accepted = LogIndex {
        keys: vec![("agent_id", Some(1)), ("audit_id", Some(1))],
        options: Some(LogIndexOptions { sparse: None, hidden: None, partial_filter_present: false, unique: Some(true) }),
    };
    let hidden = LogIndex {
        keys: vec![("agent_id", Some(1)), ("audit_id", Some(1))],
        options: Some(LogIndexOptions { sparse: None, hidden: Some(true), partial_filter_present: false, unique: Some(true) }),
    };
    let reordered = LogIndex {
        keys: vec![("audit_id", Some(1)), ("agent_id", Some(1))],
        options: Some(LogIndexOptions { sparse: None, hidden: None, partial_filter_present: false, unique: Some(true) }),
    };
    let yes = log_index_matches(order, &accepted);
    let no_hidden = log_index_matches(order, &hidden);
    let no_reordered = log_index_matches(order, &reordered);
    assert(yes && !no_hidden && !no_reordered); // checks log_index_matches_rule as log-keyset-index with log_index_requires_order_and_visibility in frozen_log_indexes_keep_their_exact_columns
}

pub fn later_exact_log_index_is_usable() {
    use cma_account::log_keyset_policy::{installed_log_order, LogIndex, LogIndexOptions, LogOrder};
    let order = LogOrder { prefix: "agent_id", direction: 1, fields: &["_id"], needs_unique_index: false };
    let indexes = [
        LogIndex { keys: vec![("agent_id", Some(1)), ("_id", Some(1))], options: None },
        LogIndex {
            keys: vec![("agent_id", Some(1)), ("_id", Some(1))],
            options: Some(LogIndexOptions { sparse: Some(false), hidden: Some(false), partial_filter_present: false, unique: None }),
        },
    ];
    let accepted = installed_log_order(order, &indexes);
    let refused = installed_log_order(order, &[]);
    assert(accepted == Some(order) && refused.is_none()); // checks installed_log_order_rule as log-keyset-installed with later_exact_log_index_is_usable in frozen_log_indexes_keep_their_exact_columns
}

pub fn only_namespace_missing_permits_log_fallback(code: Option<i32>) {
    use cma_account::log_keyset_policy::missing_log_namespace;
    let missing = missing_log_namespace(Some(26));
    let denied = missing_log_namespace(Some(13));
    let unknown = missing_log_namespace(None);
    let observed = missing_log_namespace(code);
    assert(missing && !denied && !unknown && (observed <==> code == Some(26))); // checks missing_log_namespace_rule as log-keyset-namespace with only_namespace_missing_permits_log_fallback in frozen_log_indexes_keep_their_exact_columns
}

pub fn log_cursor_keeps_its_exact_values(a: u64, b: u64) {
    use cma_account::log_keyset_policy::{log_key_values, LogOrder};
    let order = LogOrder { prefix: "agent_id", direction: 1, fields: &["incarnation", "ordinal"], needs_unique_index: true };
    let supplied = [Some(a), Some(b)];
    let incomplete = [Some(a), None];
    let complete = log_key_values(order, &supplied);
    let missing = log_key_values(order, &incomplete);
    let short = log_key_values(order, &[Some(a)]);
    proof {
        assert forall |i: int| 0 <= i < supplied@.len()
            implies (#[trigger] supplied@[i]).is_some() by {
            assert(i == 0 || i == 1);
        }
        if let Some(keys) = &missing {
            let second = keys@[1];
            assert(incomplete@[1] == Some(second.1));
        }
    }
    assert(complete matches Some(keys) && keys@.len() == 2 && keys@[0].0@ == "incarnation"@ && keys@[0].1 == a // checks log_key_values_rule as log-keyset-values with log_cursor_keeps_its_exact_values in frozen_log_keysets_keep_exclusive_prefixes
        && keys@[1].0@ == "ordinal"@ && keys@[1].1 == b && missing.is_none() && short.is_none());
}

pub fn log_continuation_uses_every_exclusive_range(a: u64, b: u64, c: u64) {
    use cma_account::log_keyset_policy::log_continuation;
    let position = [("incarnation", a), ("evidence_generation", b), ("_id", c)];
    let plan = log_continuation(&position);
    assert(plan.alternatives@ == "$or"@ && plan.comparison@ == "$gt"@ && plan.ranges@.len() == 3 // checks log_continuation_rule as log-keyset-continuation with log_continuation_uses_every_exclusive_range in frozen_log_keysets_keep_exclusive_prefixes
        && plan.ranges@[0].equal@.len() == 0 && plan.ranges@[0].greater == ("incarnation", a)
        && plan.ranges@[1].equal@ =~= seq![("incarnation", a)] && plan.ranges@[1].greater == ("evidence_generation", b)
        && plan.ranges@[2].equal@ =~= seq![("incarnation", a), ("evidence_generation", b)] && plan.ranges@[2].greater == ("_id", c));
}

}
