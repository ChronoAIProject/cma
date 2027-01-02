use cma_platform::profiles::service_selection::*;
use vstd::prelude::*;

verus! {

pub fn check_credential_service() {
    use ServiceSource::*;
    let selected = credential_service("x", Selected, false, "m", "l", "s");
    let baseline = credential_service("x", Baseline, true, "m", "l", "s");
    let unrelated = credential_service("x", Provider, true, "m", "l", "s");
    let legacy = credential_service("l", Baseline, true, "m", "l", "s");
    let subscription = credential_service("s", Selected, false, "m", "l", "s");
    let managed = credential_service("m", Provider, true, "m", "l", "s");
    let own = credential_service("m", Selected, false, "m", "l", "s");
    proof {
        reveal_strlit("m"); reveal_strlit("s"); reveal_strlit("l"); reveal_strlit("x");
    }
    assert(selected && baseline && !unrelated && !legacy && !subscription && managed);
    assert(!own); // checks credential_service_rule with service_selection_client::check_credential_service in service_selection::credential_grants_match_the_profile_and_baseline
}

pub fn check_inline_services(requested: &[String]) {
    let result = inline_services(requested, &[], false);
    assert(requested@.len() == 64 ==> !(result matches Err(ServiceRefusal::TooMany)));
    assert(requested@.len() == 65 ==> result matches Err(ServiceRefusal::TooMany)); // checks inline_services_rule with service_selection_client::check_inline_services in service_selection::inline_scopes_preserve_limits_errors_and_first_occurrences
    let baseline = inline_services(&[], &["B"], false);
    let empty = inline_services(&[], &["B"], true);
    proof {
        assert(empty is Ok && baseline is Ok);
        assert(empty.unwrap()@.map_values(|s: &str| s@).len() == 0);
    }
    assert(empty matches Ok(v) && v@.len() == 0);
    assert(baseline.unwrap()@.map_values(|s: &str| s@) =~= seq!["B"@]); // checks inline_services_rule as inline_services_baseline with service_selection_client::check_inline_services in service_selection::inline_scopes_preserve_limits_errors_and_first_occurrences definition of profiles::service_selection::inline_services
    let repeated = ["A".to_owned(), "A".to_owned()];
    let none: [&str; 0] = [];
    let distinct = inline_services(&repeated, &none, false);
    let legacy = inline_services(&repeated, &[], true);
    proof {
        reveal_strlit("A");
        reveal_with_fuel(vstd::utf8::encode_utf8, 2);
        assert("A"@.drop_first() =~= Seq::<char>::empty());
        assert forall |i: int| 0 <= i < 2 implies valid_service_name(#[trigger] repeated@[i]) by {
            assert(i == 0 || i == 1);
            assert(repeated@[i]@[0] == 'A');
        }
        reveal_with_fuel(service_prefix, 3);
        assert(legacy is Ok && distinct is Ok);
        assert(legacy.unwrap()@.map_values(|s: &str| s@).len() == 2);
        assert(none@ =~= seq![]);
        let first = service_prefix(repeated@, none@, false, 1);
        assert(first =~= seq!["A"@]);
        assert(first[0] == "A"@);
        assert(first.contains("A"@));
        assert(service_prefix(repeated@, none@, false, 2) == first);
    }
    assert(legacy matches Ok(v) && v@.len() == 2);
    assert(distinct.unwrap()@.map_values(|s: &str| s@) =~= seq!["A"@]); // checks inline_services_rule as inline_services_duplicate with service_selection_client::check_inline_services in service_selection::inline_scopes_preserve_limits_errors_and_first_occurrences definition of profiles::service_selection::inline_services
}

}
