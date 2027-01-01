use cma_sandbox_ops::lifecycle_service_selection_rules::{
    lifecycle_service_prefix, lifecycle_service_present, service_present, lifecycle_services, lifecycle_text_id, LifecycleServiceError::*,
};
use cma_sandbox_ops::lifecycle_setup_rules::SetupBehavior::*;
use vstd::prelude::*;
use vstd::string::{is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

verus! {

pub fn check_lifecycle_text_id_rule() {
    proof {
        reveal_strlit("a");
        assert("a"@ =~= seq!['a']);
        is_ascii_spec_bytes("a");
        assert("a".spec_bytes() =~= seq![97u8]);
        reveal_strlit("");
        assert(""@ =~= Seq::<char>::empty());
        is_ascii_spec_bytes("");
        assert("".spec_bytes() =~= Seq::<u8>::empty());
        reveal_strlit("a\0b");
        assert("a\0b"@ =~= seq!['a', '\0', 'b']);
        is_ascii_spec_bytes("a\0b");
        assert("a\0b".spec_bytes() =~= seq![97u8, 0u8, 98u8]);
    }
    let present = lifecycle_text_id("a", true);
    let empty = lifecycle_text_id("", false);
    let image_control = lifecycle_text_id("a\0b", false);
    let service_control = lifecycle_text_id("a\0b", true);
    assert(present && !empty && image_control && !service_control); // checks lifecycle_text_id_rule with lifecycle_service_selection_client::check_lifecycle_text_id_rule in lifecycle_validation::lifecycle_text_id_preserves_unicode_and_control_policy
}

pub fn check_lifecycle_service_present_rule() {
    proof {
        reveal_strlit("alpha");
        reveal_strlit("beta");
        reveal_strlit("Beta");
    }
    let list = ["alpha", "beta"];
    let later = lifecycle_service_present(&list, "beta");
    let foreign = lifecycle_service_present(&list, "Beta");
    let absent = lifecycle_service_present(&[], "alpha");
    assert(later && !foreign && !absent); // checks lifecycle_service_present_rule with lifecycle_service_selection_client::check_lifecycle_service_present_rule in lifecycle_validation::service_roster_keeps_baseline_order_and_legacy_duplicates
}

pub fn check_lifecycle_services_rule() {
    proof {
        reveal_strlit("c");
        assert("c"@ =~= seq!['c']);
        is_ascii_spec_bytes("c");
        assert("c".spec_bytes() =~= seq![99u8]);
        reveal_strlit("a");
        assert("a"@ =~= seq!['a']);
        is_ascii_spec_bytes("a");
        assert("a".spec_bytes() =~= seq![97u8]);
        reveal_strlit("b");
        assert("b"@ =~= seq!['b']);
        is_ascii_spec_bytes("b");
        assert("b".spec_bytes() =~= seq![98u8]);
        reveal_strlit("");
        assert(""@ =~= Seq::<char>::empty());
        is_ascii_spec_bytes("");
        assert("".spec_bytes() =~= Seq::<u8>::empty());
        reveal_with_fuel(lifecycle_service_prefix, 5);
    }
    let baseline = ["c"];
    let requests = ["a", "c", "a", "b"];
    proof {
        assert(baseline@ =~= seq!["c"]);
        assert(requests@ =~= seq!["a", "c", "a", "b"]);
        assert("a"@ != "b"@ && "a"@ != "c"@ && "b"@ != "c"@);
        assert(forall|i: int| 0 <= i < requests@.len() ==>
            requests@[i] == "a" || requests@[i] == "b" || requests@[i] == "c") by {
            assert(requests@.len() == 4);
        };
        assert(lifecycle_service_prefix(true, baseline@, requests@, 4) =~= seq!["a", "c", "a", "b"]);
        assert(!service_present(seq!["c"], "a"));
        assert(service_present(seq!["c", "a"], "c")) by {
            assert(seq!["c", "a"][0]@ == "c"@);
        };
        assert(service_present(seq!["c", "a"], "a")) by {
            assert(seq!["c", "a"][1]@ == "a"@);
        };
        assert(!service_present(seq!["c", "a"], "b"));
        assert(lifecycle_service_prefix(false, baseline@, requests@, 1) =~= seq!["c", "a"]);
        assert(lifecycle_service_prefix(false, baseline@, requests@, 2) =~= seq!["c", "a"]);
        assert(lifecycle_service_prefix(false, baseline@, requests@, 3) =~= seq!["c", "a"]);
        assert(lifecycle_service_prefix(false, baseline@, requests@, 4) =~= seq!["c", "a", "b"]);
    }
    let legacy = lifecycle_services(Legacy, &baseline, &requests);
    let current = lifecycle_services(PromptRepository, &baseline, &requests);
    let invalid_last = lifecycle_services(PromptRepository, &baseline, &["a", ""]);
    let ghost expected = legacy.is_ok() && legacy.unwrap()@ == seq!["a", "c", "a", "b"]
        && current.is_ok() && current.unwrap()@ == seq!["c", "a", "b"] && invalid_last == Err(Invalid);
    assert(expected); // checks lifecycle_services_rule with lifecycle_service_selection_client::check_lifecycle_services_rule in lifecycle_validation::service_roster_keeps_baseline_order_and_legacy_duplicates
}

}
