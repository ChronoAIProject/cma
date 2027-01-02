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

}
