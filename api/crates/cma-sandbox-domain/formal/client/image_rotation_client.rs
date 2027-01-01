use cma_sandbox_domain::store::{check_image_rotation_fields, SandboxStoreError};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_image_rotation(id: &str, time: Option<u64>, version: &str) {
    proof {
        reveal_strlit("a");
        reveal_strlit("");
        vstd::string::is_ascii_spec_bytes("a");
    }
    let valid = check_image_rotation_fields("a", Some(0), "a");
    let absent = check_image_rotation_fields("a", None, "a");
    assert(valid == Ok(()) && match absent { // checks image_rotation_fields_rule with image_rotation_client::check_image_rotation in store_cases::image_rotation_checks_time_and_version_bytes
        Err(SandboxStoreError::InvalidTransaction(message)) => message@ == "sandbox maintenance request is invalid"@,
        _ => false,
    });
    let unnamed = check_image_rotation_fields("a", Some(0), "");
    assert(unnamed is Err);
    let result = check_image_rotation_fields(id, time, version);
    assert(result is Ok ==> time is Some && version.spec_bytes().len() < 513);
    assert(result is Ok ==> exists|i: int| 0 <= i < id@.len() && !(#[trigger] id@[i]).is_whitespace());
    assert(result is Ok ==> exists|i: int| 0 <= i < version@.len() && !(#[trigger] version@[i]).is_whitespace());
}

}
