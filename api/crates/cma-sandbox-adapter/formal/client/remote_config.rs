use cma_sandbox_adapter::connection::config_policy::{
    remote_canonical_origin, remote_credential_text_allowed, remote_origin_fields_allowed,
    RemoteOriginFields,
};
use vstd::prelude::*;
use cma_sandbox_adapter::connection::config_policy::remote_uses_metadata;

verus! {

pub fn check_remote_authentication_mode() {
    let absent = remote_uses_metadata(None);
    let file = remote_uses_metadata(Some(false));
    let metadata = remote_uses_metadata(Some(true));
    assert(!absent && !file && metadata); // checks remote_authentication_rule with check_remote_authentication_mode in remote_authentication_mode_keeps_absent_and_file_on_standard_transport
}

pub fn check_remote_origin_fields(length: usize, fields: RemoteOriginFields<'_>) {
    let ghost excluded = length > 2_048 || fields.scheme@ != seq!['h', 't', 't', 'p', 's']
        || fields.host is None || fields.username@.len() > 0
        || fields.password is Some || fields.path@ != seq!['/']
        || fields.query is Some || fields.fragment is Some;
    let accepted = remote_origin_fields_allowed(length, fields);
    proof {
        reveal_strlit("https");
        reveal_strlit("/");
        assert("https"@ =~= seq!['h', 't', 't', 'p', 's']);
        assert("/"@ =~= seq!['/']);
    }
    assert(!accepted == excluded); // checks remote_origin_fields_rule with check_remote_origin_fields in remote_configuration_preserves_origin_and_unicode_path_edges

    let admitted = remote_origin_fields_allowed(2_048, RemoteOriginFields {
        scheme: "https", host: Some("h"), username: "", password: None,
        path: "/", query: None, fragment: None,
    });
    let query = remote_origin_fields_allowed(2_048, RemoteOriginFields {
        scheme: "https", host: Some("h"), username: "", password: None,
        path: "/", query: Some(""), fragment: None,
    });
    proof { reveal_strlit(""); }
    assert(admitted && !query);
}

pub fn check_remote_canonical_origin(entered: &str, canonical: &str) {
    let accepted = remote_canonical_origin(entered, canonical);
    assert(!accepted == (entered@ != canonical@)); // checks remote_canonical_origin_rule with check_remote_canonical_origin in remote_configuration_preserves_origin_and_unicode_path_edges
    let exact = remote_canonical_origin("https://host", "https://host");
    let slash = remote_canonical_origin("https://host/", "https://host");
    proof { reveal_strlit("https://host"); reveal_strlit("https://host/"); }
    assert(exact && !slash);
}

pub fn check_remote_credential_text(path: &[u8]) {
    let accepted = remote_credential_text_allowed(path);
    let ghost expected = path@.len() < 4_097 && forall |i: int| 0 <= i < path@.len() ==> {
        let byte = #[trigger] path@[i];
        0x20 <= byte && byte != 0x7f && (byte != 0xc2 || i + 1 >= path@.len()
            || path@[i + 1] < 0x80 || path@[i + 1] >= 0xa0)
    };
    assert(accepted == expected); // checks remote_credential_text_rule with check_remote_credential_text in remote_configuration_preserves_origin_and_unicode_path_edges
    let printable = remote_credential_text_allowed(&[0xc2, 0xa0]);
    let c1 = remote_credential_text_allowed(&[0xc2, 0x9f]);
    let nul = remote_credential_text_allowed(&[b'/', 0]);
    assert(printable && !c1 && !nul);
}

}
