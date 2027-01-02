use cma_auth::access_consent::*;
use vstd::prelude::*;

verus! {

pub fn check_connection_choice() {
    let row = ListedService {
        id: "local", slug: None, catalog_id: Some("ref"), catalog_slug: Some("requested"),
        source: Some("org"), allowed: None, active: Some(true),
    };
    let lookup = connection_choice(&[row], "requested", None, false);
    let absent = connection_choice(&[], "requested", None, true);
    proof {
        reveal_with_fuel(connections, 2);
        reveal_strlit("local");
        reveal_strlit("requested");
    }
    assert(absent is Refuse);
    assert(lookup is ReadCatalog); // checks connection_choice_rule with access_consent_client::check_connection_choice in access_consent::direct_refusal_precedes_unique_authorized_alias_recovery
}

pub fn check_connection_plan() {
    let names = ["first", "second"];
    let rows: &[ListedService] = &[];
    let wanted: &[&str] = &names;
    let result = connection_plan(rows, wanted, None, false);
    proof {
        assert(exists |steps: Seq<Lookup>| #[trigger] grant_trace(rows@, wanted@, None, false, steps, result));
        let ghost trace = choose |steps: Seq<Lookup>| #[trigger] grant_trace(rows@, wanted@, None, false, steps, result);
        assert(grant_trace(rows@, wanted@, None, false, trace, result));
        assert(trace.len() > 0);
        assert(connection_choice_rule(rows@, wanted@[0], None, false, trace[0]));
        assert(trace[0] is Refuse);
        assert(trace.len() == 1);
    }
    let empty = connection_plan(&[], &[], None, false);
    assert(result == Err::<Vec<(usize, Option<&str>)>, GrantStop>(GrantStop::Refused(0)));
    assert(empty == Err::<Vec<(usize, Option<&str>)>, GrantStop>(GrantStop::Empty)); // checks connection_plan_rule with access_consent_client::check_connection_plan in access_consent::first_unresolved_request_and_first_route_per_id_win
}


pub fn check_missing_names() {
    let required = [(String::new(), Some(String::new()))];
    let absent = missing_names(true, Some(true), None, &required);
    let complete = missing_names(true, Some(true), Some(&[]), &required);
    proof { reveal_with_fuel(gap_names, 2); }
    assert(complete is Some && complete.unwrap()@.len() == 0);
    assert(absent is None); // checks missing_names_rule with access_consent_client::check_missing_names in access_consent::every_uncovered_connection_must_have_a_name
}

pub fn check_review_services() {
    let missing = review_services(ReviewPoint::Owner { owner: "amy", subject: None, valid: true });
    let crossed = review_services(ReviewPoint::Owner { owner: "amy", subject: Some("Amy"), valid: true });
    let invalid = review_services(ReviewPoint::Owner { owner: "amy", subject: Some("amy"), valid: false });
    let exact = review_services(ReviewPoint::Owner { owner: "amy", subject: Some("amy"), valid: true });
    proof { reveal_strlit("amy"); reveal_strlit("Amy"); }
    assert(missing is Unavailable && crossed is Unavailable && invalid is Unavailable && exact is CheckCredential);
    let absent = review_services(ReviewPoint::Requirements { key: false, handle: false, empty: false });
    let empty = review_services(ReviewPoint::Requirements { key: false, handle: true, empty: true });
    let selected = review_services(ReviewPoint::Requirements { key: true, handle: false, empty: true });
    let needed = review_services(ReviewPoint::Requirements { key: false, handle: true, empty: false });
    assert(absent is Skip && empty is Skip && selected is ReadToken && needed is ReadToken);
    let changed = review_services(ReviewPoint::Credential {
        handle: false, empty: true, live: true, selected: Some(false),
    });
    let initial = review_services(ReviewPoint::Scope { key: false, renewed: false, missing: None });
    let final_scope = review_services(ReviewPoint::Scope { key: false, renewed: true, missing: Some(true) });
    let off = review_services(ReviewPoint::Renewed { offered: false, success: false, same: true, handle: true });
    assert(changed is Unavailable && initial is Renew && final_scope is Name);
    assert(off is Skip); // checks review_services_rule with access_consent_client::check_review_services in access_consent::key_and_new_grant_reviews_keep_their_refusal_order
}

}
