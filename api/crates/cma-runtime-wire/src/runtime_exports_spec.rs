pub use route::{other_services_valid, valid_proxy_selector};

verus! {

pub closed spec fn credential_text(credential: &RuntimeCredential) -> Seq<char> {
    credential.0@
}

pub open spec fn credential_text_rule(credential: &RuntimeCredential, result: &str) -> bool {
    result@ == credential_text(credential)
}

}
