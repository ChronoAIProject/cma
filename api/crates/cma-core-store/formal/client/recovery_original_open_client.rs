use cma_core_store::agent_capacity_recovery::{
    original_open::{
        recovery_numbered_open_required, recovery_open_retained, recovery_original_open_matches,
        RetainedOpenFields,
    },
    result_rules::RecoveryIdentity,
};
use vstd::prelude::*;

verus! {
    fn numbered_open_required_for_changed_effect_key() {
        let conventional = recovery_numbered_open_required("agent:a:open:v1", "agent:a:open:v1");
        assert(!conventional);
        proof { reveal_strlit("agent:a:open:v1"); reveal_strlit("agent:a:startup:7:open"); }
        let numbered = recovery_numbered_open_required("agent:a:startup:7:open", "agent:a:open:v1");
        assert(numbered); // checks recovery_numbered_open_rule with recovery_original_open_client::numbered_open_required_for_changed_effect_key in recovery_original_open::only_the_conventional_key_reuses_the_retained_open_alone
    }

    fn original_open_binds_both_receipt_and_conversation() {
        proof { reveal_strlit("at"); reveal_strlit("later"); reveal_strlit("open"); reveal_strlit("foreign"); }
        let retained = RetainedOpenFields { effect_key: "effect", request_digest: "digest", completed_at: "at" };
        let exact = recovery_original_open_matches(retained, retained, Some("open"), "open");
        assert(exact);
        let missing = recovery_original_open_matches(retained, retained, None, "open");
        let other = recovery_original_open_matches(retained, retained, Some("foreign"), "open");
        assert(!missing && !other);
        let changed = RetainedOpenFields { completed_at: "later", ..retained };
        let moved = recovery_original_open_matches(changed, retained, Some("open"), "open");
        assert(!moved); // checks recovery_original_open_rule with recovery_original_open_client::original_open_binds_both_receipt_and_conversation in recovery_original_open::numbered_open_binds_the_original_conversation_and_receipt
    }

    fn an_open_is_retained_for_one_agent_and_one_receipt() {
        proof { reveal_strlit("open"); reveal_strlit("other"); }
        let named = RecoveryIdentity { agent: "open", key: "key", fingerprint: "print" };
        let receipt = RetainedOpenFields { effect_key: "effect", request_digest: "digest", completed_at: "at" };
        assert("open"@.len() != "other"@.len());
        let both = recovery_open_retained(named, named, receipt, receipt, Some("open"), "open");
        let agent = recovery_open_retained(RecoveryIdentity { agent: "other", ..named }, named, receipt, receipt, Some("open"), "open");
        let conversation = recovery_open_retained(named, named, receipt, receipt, Some("other"), "open");
        assert(both && !agent && !conversation); // checks recovery_open_retained_rule with recovery_original_open_client::an_open_is_retained_for_one_agent_and_one_receipt in recovery_carrier::numbered_open_rejects_missing_mismatched_or_forged_current_evidence
    }

}
