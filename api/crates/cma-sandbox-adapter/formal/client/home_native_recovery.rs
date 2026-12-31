use cma_sandbox_adapter::home_native_recovery_policy::*;
use vstd::prelude::*;

verus! {

pub fn check_native_home_recovery_claim(
    held: Option<&u32>, annotation: Option<&str>, expected: &str, observed: Option<&str>,
) {
    let accepted = native_home_recovery_claim(held, annotation, expected, observed);
    assert(accepted == !(held is Some || annotation is None || observed is None // checks native_home_recovery_claim_rule with check_native_home_recovery_claim in native_home_inventory_validates_each_claim_before_acceptance
        || (observed is Some && observed->Some_0@ != expected@)));
    proof { reveal_strlit("wanted"); reveal_strlit("other"); reveal_strlit(""); }
    let marked = native_home_recovery_claim(None::<&u32>, Some(""), "wanted", Some("wanted"));
    let duplicate = native_home_recovery_claim(Some(&1u32), Some(""), "wanted", Some("wanted"));
    let foreign = native_home_recovery_claim(None::<&u32>, Some(""), "wanted", Some("other"));
    let unmarked = native_home_recovery_claim(None::<&u32>, None, "wanted", Some("wanted"));
    let absent_label = native_home_recovery_claim(None::<&u32>, Some(""), "wanted", None);
    assert(marked && !duplicate && !foreign && !unmarked && !absent_label);
}

pub fn check_native_home_recovery_page(observed: Option<&str>, seen: &[String], remaining: u32) {
    let route = native_home_recovery_page(observed, seen, remaining);
    let ghost at_end = observed is None || observed->Some_0@.len() == 0;
    let ghost known = exists |i: int| 0 <= i < seen@.len()
        && (#[trigger] seen@[i]@) == observed->Some_0@;
    assert((route is Complete) == at_end // checks native_home_recovery_page_rule with check_native_home_recovery_page in native_home_inventory_stops_at_page_64_with_original_precedence
        && (route is Repeated) == (!at_end && known)
        && (route is Limit) == (!at_end && !known && remaining < 2)
        && (!at_end && !known && remaining >= 2 ==>
            route == NativeHomeRecoveryPage::Next {
                cursor: observed->Some_0, remaining: (remaining - 1) as u32,
            }));
    proof { reveal_strlit("next"); reveal_strlit("old"); reveal_strlit(""); }
    let mut old = String::new();
    old.push_str("old");
    let history: &[String] = &[old];
    assert(history@.len() == 1 && history@[0]@ == "old"@);
    let absent = native_home_recovery_page(None, history, 1);
    let empty = native_home_recovery_page(Some(""), history, 1);
    let repeated = native_home_recovery_page(Some("old"), history, 1);
    let limit = native_home_recovery_page(Some("next"), history, 1);
    let advance = native_home_recovery_page(Some("next"), history, 2);
    assert(NATIVE_HOME_RECOVERY_PAGES == 64);
    assert(absent is Complete && empty is Complete && repeated is Repeated && limit is Limit
        && advance == NativeHomeRecoveryPage::Next { cursor: "next", remaining: 1 });
}

pub fn check_native_home_recovery_label(digest: &[u8]) {
    let label = native_home_recovery_label(digest);
    assert((label is Some) == (digest@.len() > 51) // checks native_home_recovery_label_rule with check_native_home_recovery_label in native_home_inventory_uses_the_original_request_digest_prefix
        && (label is Some ==> label->Some_0@.len() == 52
            && forall |i: int| 0 <= i < 52 ==> (#[trigger] label->Some_0@[i]) == digest@[i]));
    let short = native_home_recovery_label(&[0u8; 51]);
    let exact = native_home_recovery_label(&[1u8; 52]);
    let longer = native_home_recovery_label(&[2u8; 53]);
    assert(short is None && exact is Some && longer is Some
        && exact->Some_0@.len() == 52 && longer->Some_0@.len() == 52);
}

}
