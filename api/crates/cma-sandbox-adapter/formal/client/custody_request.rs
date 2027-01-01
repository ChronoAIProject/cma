use cma_sandbox_adapter::permanent_custody::request_policy::{
    custody_bearer_text_allowed, custody_credential_path, custody_generation_query,
    custody_request_payload, custody_upload_path,
};
use vstd::prelude::*;

verus! {

pub fn check_custody_bearer_text() {
    let empty = custody_bearer_text_allowed(&[]);
    let space = custody_bearer_text_allowed(&[32]);
    let first = custody_bearer_text_allowed(&[33]);
    let last = custody_bearer_text_allowed(&[126]);
    let del = custody_bearer_text_allowed(&[33, 127]);
    let non_ascii = custody_bearer_text_allowed(&[128]);
    assert(!empty && !space && first && last && !del && non_ascii); // checks custody_bearer_text_rule with check_custody_bearer_text in permanent_custody::custody_bearer_text_preserves_ascii_boundaries
}

pub fn check_custody_credential_path(writer: bool, write_path: Option<&u64>, verify_path: &u64) {
    let result = custody_credential_path(writer, write_path, verify_path);
    let write_fixture = 17u64;
    let verify_fixture = 43u64;
    let create = custody_credential_path(true, Some(&write_fixture), &verify_fixture);
    let absent = custody_credential_path(true, None, &verify_fixture);
    let read = custody_credential_path(false, Some(&write_fixture), &verify_fixture);
    let ghost independent = match result {
        None => writer && write_path is None,
        Some(path) => (writer && write_path == Some(path)) || (!writer && path == verify_path),
    };
    assert(independent && create == Some(&write_fixture) && absent is None && read == Some(&verify_fixture)); // checks custody_credential_path_rule with check_custody_credential_path in permanent_custody::custody_reads_always_use_the_independent_verifier
}

pub fn check_custody_upload_path(upload: bool) {
    let observed = custody_upload_path(upload);
    let create = custody_upload_path(true);
    let read = custody_upload_path(false);
    proof { reveal_strlit("upload"); }
    let ghost upload_segment = match create {
        Some(segment) => segment@ == "upload"@,
        None => false,
    };
    assert((observed is Some) == upload && upload_segment && read is None); // checks custody_upload_path_rule with check_custody_upload_path in permanent_custody::custody_request_shape_keeps_original_provider_fields
}

pub fn check_custody_request_payload(body: Option<u64>) {
    let payload = custody_request_payload(body);
    let sent = custody_request_payload(Some(17u64));
    let absent = custody_request_payload(None::<u64>);
    proof { reveal_strlit("application/octet-stream"); }
    let ghost exact = match payload {
        Some((kind, value)) => kind@ == "application/octet-stream"@ && body == Some(value),
        None => body is None,
    };
    let ghost original_payload = match sent {
        Some((kind, value)) => kind@ == "application/octet-stream"@ && value == 17,
        None => false,
    };
    assert(exact && original_payload && absent is None); // checks custody_request_payload_rule with check_custody_request_payload in permanent_custody::custody_request_shape_keeps_original_provider_fields
}

pub fn check_custody_generation_query(generation: Option<&str>) {
    let query = custody_generation_query(generation);
    let exact = custody_generation_query(Some("001"));
    let absent = custody_generation_query(None);
    proof { reveal_strlit("generation"); reveal_strlit("001"); }
    let ghost same = match query {
        Some((field, sent)) => field@ == "generation"@ && generation == Some(sent),
        None => generation is None,
    };
    let ghost original_generation = match exact {
        Some((field, sent)) => field@ == "generation"@ && sent@ == "001"@,
        None => false,
    };
    assert(same && original_generation && absent is None); // checks custody_generation_query_rule with check_custody_generation_query in permanent_custody::custody_request_shape_keeps_original_provider_fields
}

}
