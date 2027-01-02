use cma_core_store::agent_worker_transaction::retry_audit::rules::*;
use vstd::prelude::*;

verus! {

fn an_audit_expires_at_one_hour() {
    let last = audit_fresh(3_599_999_999_999);
    let hour = audit_fresh(3_600_000_000_000);
    assert(last && !hour); // checks audit_fresh_rule with retry_audit_client::an_audit_expires_at_one_hour in retry_audit::only_a_fresh_audit_of_the_same_incarnation_counts
}

fn only_the_audited_incarnation_is_recent() {
    let audited = AuditedAgent { creation_key: "key-a", fingerprint: "print-a" };
    let exact = audit_recent(Some((audited, 7)), audited);
    let absent = audit_recent(None, audited);
    let expired = audit_recent(Some((audited, 3_600_000_000_000)), audited);
    let rekeyed = audit_recent(Some((audited, 7)), AuditedAgent { creation_key: "key-ab", ..audited });
    let changed = audit_recent(Some((audited, 7)), AuditedAgent { fingerprint: "print-ab", ..audited });
    proof {
        reveal_strlit("key-a"); reveal_strlit("key-ab"); reveal_strlit("print-a"); reveal_strlit("print-ab");
        assert("key-a"@.len() != "key-ab"@.len());
        assert("print-a"@.len() != "print-ab"@.len());
    }
    assert(exact && !absent && !expired && !rekeyed && !changed); // checks audit_recent_rule with retry_audit_client::only_the_audited_incarnation_is_recent in retry_audit::only_a_fresh_audit_of_the_same_incarnation_counts
}

fn the_map_is_full_at_its_fixed_size() {
    let below = audits_full(9_999);
    let full = audits_full(10_000);
    assert(!below && full); // checks audits_full_rule with retry_audit_client::the_map_is_full_at_its_fixed_size in retry_audit::a_full_map_loses_only_its_oldest_audit
}

fn only_a_greatest_age_is_evicted() {
    let ages: [u128; 4] = [5, 9, 9, 2];
    let empty: [u128; 0] = [];
    let picked = oldest_audit(&ages);
    let none = oldest_audit(&empty);
    proof { assert(ages@[0] == 5 && ages@[1] == 9 && ages@[2] == 9 && ages@[3] == 2); }
    assert((picked matches Some(index) && (index == 1 || index == 2)) && none is None); // checks oldest_audit_rule with retry_audit_client::only_a_greatest_age_is_evicted in retry_audit::a_full_map_loses_only_its_oldest_audit
}

}
