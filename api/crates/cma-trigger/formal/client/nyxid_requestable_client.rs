use cma_trigger::nyxid::requestable_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_nyxid_requestable_credential(value: &str) {
    let absent = nyxid_requestable_credential(None);
    assert(absent is LookupOwner); // checks nyxid_requestable_credential_result with check_nyxid_requestable_credential in owner_authority_selects_the_exact_catalog_credential

    let supplied = nyxid_requestable_credential(Some("presented-authority"));
    assert(match supplied { NyxidRequestableCredential::Presented { value: chosen } => chosen@ == "presented-authority"@, _ => false });
    let empty = nyxid_requestable_credential(Some(""));
    assert(match empty { NyxidRequestableCredential::Presented { value: chosen } => chosen@ == ""@, _ => false });
    let unchanged = nyxid_requestable_credential(Some(value));
    assert(match unchanged { NyxidRequestableCredential::Presented { value: chosen } => chosen@ == value@, _ => false });
}

pub fn check_nyxid_requestable_feed(status: u16) {
    let paginated = nyxid_requestable_feed_complete(200,false,true);
    assert(!paginated); // checks nyxid_requestable_feed_result with check_nyxid_requestable_feed in incomplete_feeds_are_rejected
    let literal = nyxid_requestable_feed_complete(200,false,false);
    assert(literal);
    let complete = nyxid_requestable_feed_complete(status,false,false);
    assert(complete == (status == 200));
}

pub fn check_nyxid_requestable_bound(limit: usize) {
    let oversized = nyxid_requestable_feeds_bounded(1,1001,1000);
    assert(!oversized); // checks nyxid_requestable_bound_result with check_nyxid_requestable_bound in requestable_snapshot_requires_all_owner_scoped_complete_feeds
    let exact = nyxid_requestable_feeds_bounded(1000,1000,1000);
    assert(exact);
    let both = nyxid_requestable_feeds_bounded(limit,limit,limit);
    assert(both);
}

pub fn check_nyxid_requestable_keys() {
    let blank = [""];
    assert(blank@[0] == "");
    assert(blank@[0]@.len() == 0) by { reveal_strlit(""); }
    let missing = nyxid_requestable_keys_present(&blank);
    assert(!missing); // checks nyxid_requestable_keys_result with check_nyxid_requestable_keys in requestable_catalog_pins_authority_and_approval_fingerprints
    let keys = ["catalog", "slug"];
    assert forall|i:int| 0 <= i < 2 implies (#[trigger] keys@[i])@.len() > 0 by {
        reveal_strlit("catalog");
        reveal_strlit("slug");
        if i != 0 { assert(i == 1); }
    }
    let present = nyxid_requestable_keys_present(&keys);
    assert(present);
}

pub fn check_nyxid_requestable_offering(kind: &str) {
    let inference = nyxid_requestable_offering("http",true);
    assert(!inference); // checks nyxid_requestable_offering_result with check_nyxid_requestable_offering in requestable_catalog_pins_authority_and_approval_fingerprints
    let http = nyxid_requestable_offering("http",false);
    assert(http);
    let projected = nyxid_requestable_offering(kind,false);
    assert(projected == (kind@ == "http"@));
}

pub fn check_nyxid_requestable_identity(active: bool) {
    assert("internal"@ != "connection"@) by(compute);
    let reserved = nyxid_requestable_identity(true,"public","internal",true);
    assert(!reserved); // checks nyxid_requestable_identity_result with check_nyxid_requestable_identity in requestable_catalog_pins_authority_and_approval_fingerprints
    let public = nyxid_requestable_identity(true,"public","internal",false);
    assert(public);
    let usable = nyxid_requestable_identity(active,"public","connection",false);
    assert(usable == active);
}

pub fn check_nyxid_requestable_target(expected: &str, actual: &str) {
    let foreign = nyxid_requestable_target_matches("http","http",false);
    assert(!foreign); // checks nyxid_requestable_target_result with check_nyxid_requestable_target in requestable_catalog_pins_authority_and_approval_fingerprints
    let bound = nyxid_requestable_target_matches("http","http",true);
    assert(bound);
    let matching = nyxid_requestable_target_matches(expected,actual,true);
    assert(matching == (expected@ == actual@));
}

pub fn check_nyxid_requestable_endpoint(scheme: &str, host: bool) {
    let query = nyxid_requestable_endpoint_allowed("https",true,"",false,true,false);
    assert(!query); // checks nyxid_requestable_endpoint_result with check_nyxid_requestable_endpoint in requestable_catalog_pins_authority_and_approval_fingerprints
    let endpoint = nyxid_requestable_endpoint_allowed("https",true,"",false,false,false);
    assert(endpoint) by { reveal_strlit(""); }
    let observed = nyxid_requestable_endpoint_allowed(scheme,host,"",false,false,false);
    assert(observed ==> scheme@ == "https"@ && host);
}

pub fn check_nyxid_requestable_auth() {
    assert("none"@ != "basic"@ && "basic"@ != "bearer"@ && "basic"@ != "header"@
        && "basic"@ != "query"@ && "basic"@ != "path"@) by(compute);
    let refused = nyxid_requestable_auth("none","basic");
    assert(refused is Omit); // checks nyxid_requestable_auth_result with check_nyxid_requestable_auth in requestable_catalog_pins_authority_and_approval_fingerprints
    let stored = nyxid_requestable_auth("none","none");
    assert(stored is Stored);
    let documented = nyxid_requestable_auth("none","header");
    assert(documented is ProviderFallback) by { assert("none"@ != "header"@) by(compute); }
}

pub fn check_nyxid_requestable_binding() {
    assert("notes"@ != "renamed"@ && "catalog"@ != "foreign"@) by(compute);
    let alias = nyxid_requestable_binding("notes","catalog","owner-row","renamed",Some("catalog"));
    assert(alias is Other); // checks nyxid_requestable_binding_result with check_nyxid_requestable_binding in requestable_catalog_pins_owner_collision_and_canonical_precedence
    let bound = nyxid_requestable_binding("notes","catalog","owner-row","notes",Some("catalog"));
    assert(bound is Canonical);
    let conflict = nyxid_requestable_binding("notes","catalog","notes","renamed",Some("foreign"));
    assert(conflict is Collision);
}

pub fn check_nyxid_requestable_connection(canonical: &str, fallback: &str) {
    let duplicate = nyxid_requestable_connection(Some("one"),true,Some("fallback"));
    assert(duplicate is None); // checks nyxid_requestable_connection_result with check_nyxid_requestable_connection in requestable_catalog_pins_owner_collision_and_canonical_precedence
    let official = nyxid_requestable_connection(Some(canonical),false,Some(fallback));
    assert(official is Some && official->0@ == canonical@);
    let alternative = nyxid_requestable_connection(None,false,Some(fallback));
    assert(alternative is Some && alternative->0@ == fallback@);
}
}
