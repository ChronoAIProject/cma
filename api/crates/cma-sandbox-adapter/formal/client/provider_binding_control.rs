use cma_runtime_wire::runtime_failure::capacity::RuntimeWorkloadClass;
use cma_sandbox_adapter::{hosted_provider_backend_policy::*, hosted_provider_binding_state::*, hosted_provider_control::*};
use vstd::prelude::*;

verus! {

pub fn binding_identity() {
    assert("x"@ != "y"@) by(compute);
    let same = binding_identity_matches("x","x"); let different = binding_identity_matches("x","y");
    assert(same && !different); // checks binding_identity_matches_rule with provider_binding_control::binding_identity in provider_binding_control::original_binding_and_reply_rules
}

pub fn binding_digest() {
    let lowercase = [b'a';64];
    let uppercase = [b'F';64];
    let invalid = [b'G';64];
    let truncated = [b'a';63];
    proof {
        assert(forall |i: int| 0 <= i < 64 ==> #[trigger] lowercase@[i] == b'a');
        assert(forall |i: int| 0 <= i < 64 ==> #[trigger] uppercase@[i] == b'F');
        assert(forall |i: int| 0 <= i < 64 ==> binding_hex_byte(#[trigger] lowercase@[i]));
        assert(forall |i: int| 0 <= i < 64 ==> binding_hex_byte(#[trigger] uppercase@[i]));
        assert(invalid@[0] == b'G');
    }
    let lower = native_binding_digest_allowed(&lowercase);
    let upper = native_binding_digest_allowed(&uppercase);
    let wrong = native_binding_digest_allowed(&invalid);
    let short = native_binding_digest_allowed(&truncated);
    assert(lower && upper && !wrong && !short); // checks native_binding_digest_rule with provider_binding_control::binding_digest in provider_binding_control::original_binding_and_reply_rules
}

pub fn redacted_failure() {
    let empty = fields_to_redact(Some(7u64),0); let present = fields_to_redact(Some(7u64),1);
    assert(empty is None && present == Some(7)); // checks native_control_redaction_rule with provider_binding_control::redacted_failure in provider_binding_control::original_binding_and_reply_rules
}

pub fn native_capacity_class() {
    let cache = control_request_class(true); let other = control_request_class(false);
    assert(cache == RuntimeWorkloadClass::Control && other == RuntimeWorkloadClass::Ordinary); // checks native_control_class_rule with provider_binding_control::native_capacity_class in provider_binding_control::original_binding_and_reply_rules
}

pub fn exact_created_runtime() {
    assert("x"@ != "y"@) by(compute);
    let original = created_runtime_choice("x",None); let same = created_runtime_choice("x",Some("x")); let other = created_runtime_choice("x",Some("y"));
    assert(original is Created && same is Reconciled && other is Refuse); // checks created_runtime_choice_rule with provider_binding_control::exact_created_runtime in provider_binding_control::original_binding_and_reply_rules
}

pub fn complete_inventory() {
    assert("first"@ != "late"@) by(compute);
    let found = contains_provider_sandbox(&["first","first","late"],"late");
    let missing = contains_provider_sandbox(&["first","first"],"late");
    assert(found && !missing); // checks provider_inventory_contains_rule with provider_binding_control::complete_inventory in provider_binding_control::original_binding_and_reply_rules
}

}
