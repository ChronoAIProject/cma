use cma_runtime_wire::wire::WireOperation;
use cma_sandbox_adapter::exchange_policy::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_exchange_reply(request: WireOperation, reply: Option<WireOperation>) {
    let result = exchange_reply_matches(request, reply);
    assert(result == (reply is Some && request == reply->Some_0)); // checks exchange_reply_rule with check_exchange_reply in hosted_exchange::exchange_correlates_success_and_failure
    let yes = exchange_reply_matches(WireOperation::Browser, Some(WireOperation::Browser));
    let no = exchange_reply_matches(WireOperation::Browser, Some(WireOperation::BrowserControl));
    assert(yes && !no);
}

pub fn check_mutation_origin(provenance: Option<(u64, u8)>, authority: u64) {
    let result = mutation_origin(provenance, authority);
    assert({ // checks mutation_origin_rule with check_mutation_origin in hosted_exchange::retained_target_checks_before_reading_home
        &&& (result is Missing) == (provenance is None)
        &&& (result is Invalid) == (provenance is Some
            && (provenance->Some_0.0 == 0 || provenance->Some_0.0 > authority))
        &&& match result {
            MutationOrigin::Receiver(original) => original == provenance->Some_0.1,
            _ => true,
        }
    });
    let end = mutation_origin(Some((5u64, 42u8)), 5);
    let after = mutation_origin(Some((6u64, 42u8)), 5);
    assert(end == MutationOrigin::Receiver(42u8) && after is Invalid);
}

pub fn check_required_receiver(receiver: Option<u8>) {
    let result = required_receiver(receiver);
    assert({ // checks required_receiver_rule with check_required_receiver in hosted_exchange::live_receiver_checks_all_coordinates
        &&& (result is Missing) == (receiver is None)
        &&& match result {
            RequiredReceiver::Receiver(original) => receiver == Some(original),
            _ => true,
        }
    });
    let present = required_receiver(Some(3u8));
    let absent = required_receiver::<u8>(None);
    assert(present == RequiredReceiver::Receiver(3u8) && absent is Missing);
}

pub fn check_retained_target(expected: (&str, u64), observed: (&str, u64), home: Option<u8>) {
    let result = retained_target(expected, observed, home);
    assert({ // checks retained_target_rule with check_retained_target in hosted_exchange::retained_target_checks_before_reading_home
        &&& (result is Changed) == (expected.0@ != observed.0@ || expected.1 != observed.1)
        &&& (result is VerifyHome) == (expected.0@ == observed.0@ && expected.1 == observed.1 && home is Some)
        &&& match result {
            RetainedTarget::VerifyHome(original) => home == Some(original),
            _ => true,
        }
    });
    let exact = retained_target(("sandbox", 2), ("sandbox", 2), Some(7u8));
    let wrong = retained_target(("sandbox", 2), ("sandbox", 3), Some(7u8));
    assert(exact == RetainedTarget::VerifyHome(7u8) && wrong is Changed);
}

pub fn check_retained_home(expected: &str, observed: &str) {
    let result = retained_home_matches(expected, observed);
    assert(!result == (expected@ != observed@)); // checks retained_home_rule with check_retained_home in hosted_exchange::retained_target_checks_before_reading_home
    proof { reveal_strlit("home"); reveal_strlit("other"); }
    let exact = retained_home_matches("home", "home");
    let changed = retained_home_matches("home", "other");
    assert(exact && !changed);
}

pub fn check_live_receiver(expected: (&str, u64, &str, &str), observed: (&str, u64, &str, &str)) {
    let result = live_receiver_matches(expected, observed);
    assert({ // checks live_receiver_rule with check_live_receiver in hosted_exchange::live_receiver_checks_all_coordinates
        !result == (expected.0@ != observed.0@ || expected.1 != observed.1
            || expected.2@ != observed.2@ || expected.3@ != observed.3@)
    });
    proof { reveal_strlit("boot"); reveal_strlit("next"); }
    let exact = live_receiver_matches(("sbx", 2, "home", "boot"), ("sbx", 2, "home", "boot"));
    let changed = live_receiver_matches(("sbx", 2, "home", "boot"), ("sbx", 2, "home", "next"));
    assert(exact && !changed);
}

pub fn check_open_options(own: bool, retained: bool, slot: &str, work: &str, home: &str) {
    let result = open_options(own, retained, slot, work, home);
    let ghost nonblank = exists |i: int| 0 <= i < slot@.len() && !(#[trigger] slot@[i]).is_whitespace();
    assert({ // checks open_options_rule with check_open_options in hosted_exchange::options_keep_unicode_slots_and_absolute_paths
        &&& (result is CredentialMode) == (own != retained)
        &&& (result is Accepted) == (own == retained && nonblank
            && 0 < work.spec_bytes().len() && work.spec_bytes()[0] == 47
            && 0 < home.spec_bytes().len() && home.spec_bytes()[0] == 47)
    });
    proof {
        reveal_strlit("");
        reveal_strlit("a");
        reveal_strlit("/");
        assert("/"@ =~= seq!['/']);
        assert(vstd::utf8::is_ascii_chars("/"@));
        vstd::utf8::is_ascii_chars_encode_utf8("/"@);
        assert("/".spec_bytes() =~= seq![47u8]);
        assert("a"@.len() == 1 && "a"@[0] == 'a' && !'a'.is_whitespace());
        assert(""@.len() == 0);
    }
    let mismatch = open_options(true, false, "", "/", "/");
    let empty = open_options(true, true, "", "/", "/");
    let exact = open_options(true, true, "a", "/", "/");
    assert(mismatch is CredentialMode);
    assert(empty is RequiredFields);
    assert(exact is Accepted);
}

pub fn check_mutation_receipt(expected: (u64, &str), observed: (u64, &str)) {
    let result = mutation_receipt_matches(expected, observed);
    assert(!result == (expected.0 != observed.0 || expected.1@ != observed.1@)); // checks mutation_receipt_rule with check_mutation_receipt in hosted_exchange::receipt_and_basename_keep_exact_boundaries
    let exact = mutation_receipt_matches((2, "op"), (2, "op"));
    let stale = mutation_receipt_matches((2, "op"), (1, "op"));
    assert(exact && !stale);
}

pub fn check_path_component(bytes: &[u8]) {
    let result = path_component(bytes);
    assert({ // checks exchange_path_rule with check_path_component in hosted_exchange::receipt_and_basename_keep_exact_boundaries
        result == (bytes@.len() != 0 && bytes@.len() <= 64 && bytes@[0] != 46
            && forall |i: int| 0 <= i < bytes@.len() ==> {
                let b = #[trigger] bytes@[i];
                48 <= b <= 57 || 65 <= b <= 90 || 97 <= b <= 122 || b == 45 || b == 46 || b == 95
            })
    });
    let none: &[u8] = &[];
    let refused = path_component(none);
    assert(!refused);
}

}
