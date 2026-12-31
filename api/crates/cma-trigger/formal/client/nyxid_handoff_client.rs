use cma_trigger::nyxid::handoff_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_nyxid_handoff_url(id_valid: bool, same_origin: bool, username: &str,
    has_password: bool, has_query: bool, has_fragment: bool, valid_path: bool) {
    let query = nyxid_handoff_url_allowed(true,true,"",false,true,false,true);
    assert(!query); // checks nyxid_handoff_url_result with check_nyxid_handoff_url in handoff_create_pins_request_and_hosted_url_validation
    let clean = nyxid_handoff_url_allowed(true,true,"",false,false,false,true);
    assert(clean) by { reveal_strlit(""); }
    let accepted = nyxid_handoff_url_allowed(id_valid,same_origin,username,has_password,false,has_fragment,valid_path);
    assert(accepted ==> same_origin && id_valid && username@.len() == 0 && !has_password && !has_fragment && valid_path);
}

pub fn check_nyxid_handoff_binding(link: &str, service: &str, returned: &str) {
    assert("service"@ != "foreign"@) by(compute);
    let foreign = nyxid_handoff_binding(("link","service"),("link","foreign"));
    assert(!foreign); // checks nyxid_handoff_binding_result with check_nyxid_handoff_binding in handoff_refresh_binds_identity_and_timestamp_before_completion_effects
    let matching = nyxid_handoff_binding(("link","service"),("link","service"));
    assert(matching);
    let matched = nyxid_handoff_binding((link,service),(returned,service));
    assert(matched == (link@ == returned@));
}

pub fn check_nyxid_handoff_completion_row() {
    let duplicate = [("key","service",true),("key","other",false)];
    assert(duplicate@[0].0 == "key" && duplicate@[1].0 == "key");
    assert forall|i:int| 0 <= i < 2 implies !(#[trigger] nyxid_handoff_unique("key",duplicate@,2,i)) by {
        if i == 0 { assert(duplicate@[1].0 == "key"); }
        else { assert(duplicate@[0].0 == "key"); }
    }
    let ambiguous = nyxid_handoff_completion_row("key","service",&duplicate);
    assert(!ambiguous); // checks nyxid_handoff_completion_result with check_nyxid_handoff_completion_row in handoff_completion_requires_unique_usable_evidence_before_credential_reads
    let exact = [("key","service",true)];
    assert(nyxid_handoff_unique("key",exact@,1,0));
    assert(exists|i:int| (#[trigger] nyxid_handoff_unique("key",exact@,exact@.len() as int,i))
        && exact@[i].1@ == "service"@ && exact@[i].2) by {
        assert(exact@[0] == ("key","service",true));
    }
    let bound = nyxid_handoff_completion_row("key","service",&exact);
    assert(bound);
}

pub fn check_nyxid_handoff_readiness() {
    assert("github"@ != "api-github"@) by(compute);
    let other = nyxid_handoff_needs_readiness("github");
    assert(!other); // checks nyxid_handoff_readiness_result with check_nyxid_handoff_readiness in handoff_completion_requires_unique_usable_evidence_before_credential_reads
    let github = nyxid_handoff_needs_readiness("api-github");
    assert(github);
}
}
