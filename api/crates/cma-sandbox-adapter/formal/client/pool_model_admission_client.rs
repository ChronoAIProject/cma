use cma_runtime_wire::home_volume::{HomeVolumeMode, HomeVolumePolicy};
use cma_runtime_wire::agent_sandbox::model::dns_label_rule;
use cma_runtime_wire::provider_finality::provider_finality_digest_rule;
use cma_sandbox_adapter::pool_model_admission::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {

pub fn check_pool_model_label(observed: Option<&str>, required: &str) {
    let result = pool_model_label_matches(observed, required);
    let missing = pool_model_label_matches(None, required);
    let exact = pool_model_label_matches(Some(required), required);
    assert(result == (observed matches Some(label) && label@ == required@) && !missing && exact); // checks pool_model_label_result with pool_model_admission_client::check_pool_model_label in boundary::pool_model_admission::image_admission_preserves_exact_labels_and_refusal_order
}

pub fn check_recorded_pool_admission(contract: Option<&str>, bootstrap: Option<&str>) {
    let result = recorded_pool_admission(contract, bootstrap);
    let missing = recorded_pool_admission(None, Some("1"));
    let historical = recorded_pool_admission(Some("3"), Some("1"));
    let incompatible = recorded_pool_admission(Some("3"), None);
    let ghost legacy_contract = contract matches Some(version) && version@ == "3"@;
    let ghost legacy_bootstrap = bootstrap matches Some(version) && version@ == "1"@;
    assert((result is CheckCurrent <==> !legacy_contract) && (result is Accept <==> legacy_contract && legacy_bootstrap) && (result is Refuse <==> legacy_contract && !legacy_bootstrap) && missing is CheckCurrent && historical is Accept && incompatible is Refuse); // checks recorded_pool_admission_result with pool_model_admission_client::check_recorded_pool_admission in boundary::pool_model_admission::image_admission_preserves_exact_labels_and_refusal_order
}

pub fn check_pool_home_admission(canary: bool, mode: HomeVolumeMode, observed: Option<&str>, required: &str) {
    let result = pool_home_admission(canary, mode, observed, required);
    let wrong_canary = pool_home_admission(true, HomeVolumeMode::NativeVctEmptyV1, Some(required), required);
    let wrong_full = pool_home_admission(true, HomeVolumeMode::NativeVctFullHomeV2, None, required);
    let ghost full = mode is NativeVctFullHomeV2;
    let ghost label = observed matches Some(actual) && actual@ == required@;
    assert((result is CanaryNeedsFullHome <==> canary && !full) && (result is MissingFullHomeLabel <==> full && !label) && (result is Accepted <==> (full && label) || (!full && !canary)) && wrong_canary is CanaryNeedsFullHome && wrong_full is MissingFullHomeLabel); // checks pool_home_admission_result with pool_model_admission_client::check_pool_home_admission in boundary::pool_model_admission::image_admission_preserves_exact_labels_and_refusal_order
}

pub fn check_pool_encoding(encoding: Result<usize, u8>) {
    let result = pool_encoding_admission(encoding);
    let limit = pool_encoding_admission::<u8>(Ok(65536));
    let beyond = pool_encoding_admission::<u8>(Ok(65537));
    let invalid = pool_encoding_admission::<u8>(Err(1));
    assert((result is Unencodable <==> encoding is Err) && (result is Oversized <==> (encoding matches Ok(bytes) && bytes >= 65537)) && limit is Accepted && beyond is Oversized && invalid is Unencodable); // checks pool_encoding_admission_result with pool_model_admission_client::check_pool_encoding in boundary::pool_model_admission::image_admission_preserves_exact_labels_and_refusal_order
}

pub fn check_pool_uri_whitespace(uri: &str) {
    let result = pool_model_uri_has_whitespace(uri);
    assert(result == (exists|i: int| 0 <= i < uri@.len() && (#[trigger] uri@[i]).is_whitespace())); // checks pool_model_whitespace_result with pool_model_admission_client::check_pool_uri_whitespace in boundary::pool_model_admission::image_admission_preserves_exact_labels_and_refusal_order
}

pub fn check_pool_image(uri: &str, pinned: Option<(&str, &str)>, cpu: u32, memory: u32, home: &HomeVolumePolicy) {
    let result = pool_image_admission(uri, pinned, cpu, memory, home);
    let unpinned = pool_image_admission(uri, None, cpu, memory, home);
    let ghost pinned_image = pinned matches Some((repository, digest)) && repository.spec_bytes().len() != 0 && provider_finality_digest_rule(digest.spec_bytes());
    let ghost uri_ok = uri.spec_bytes().len() <= 2048 && !(exists|i: int| 0 <= i < uri@.len() && (#[trigger] uri@[i]).is_whitespace());
    let ghost storage_ok = dns_label_rule(encode_utf8(home.storage_class@))
        && (!(home.mode is LegacySnapshot) || dns_label_rule(encode_utf8(home.template_name@)));
    let ghost fits = pinned_image && uri_ok && cpu > 0 && cpu <= 1_048_576 && memory > 0 && memory <= 1_048_576 && storage_ok;
    assert((result is Unpinned <==> pinned is None) && (result is Accepted <==> fits) && (result is InvalidSpec <==> pinned is Some && !fits) && unpinned is Unpinned); // checks pool_image_admission_result with pool_model_admission_client::check_pool_image in boundary::pool_model_admission::image_admission_preserves_exact_labels_and_refusal_order
}

pub fn check_pool_home_policy(left: &HomeVolumePolicy, right: &HomeVolumePolicy) {
    let result = pool_home_policy_matches(left, right);
    assert(result == (left.mode == right.mode && left.capacity_gib == right.capacity_gib && left.storage_class@ == right.storage_class@ && left.template_name@ == right.template_name@ && left.template_generation@ == right.template_generation@)); // checks pool_home_policy_matches_result with pool_model_admission_client::check_pool_home_policy in boundary::pool_model_admission::claim_admission_checks_complete_home_and_all_identities
}

pub fn check_pool_claim(fields: PoolClaimAdmission<'_>) {
    let result = pool_claim_admission_allowed(fields);
    let ghost identities = {
        &&& dns_label_rule(fields.service_account.spec_bytes())
        &&& (fields.runtime_class matches Some(class) ==> dns_label_rule(class.spec_bytes()))
        &&& fields.resource_labels@.len() == 4
        &&& forall |i: int| 0 <= i < 4 ==> dns_label_rule((#[trigger] fields.resource_labels@[i]).spec_bytes())
        &&& forall |i: int| 0 <= i < fields.pull_secrets@.len() ==> dns_label_rule(encode_utf8((#[trigger] fields.pull_secrets@[i])@))
    };
    assert(result == (fields.generation != 0 && identities && provider_finality_digest_rule(fields.config_digest.spec_bytes()) && pool_home_policy_fields(fields.request_home) == pool_home_policy_fields(fields.template_home))); // checks pool_claim_admission_result with pool_model_admission_client::check_pool_claim in boundary::pool_model_admission::claim_admission_checks_complete_home_and_all_identities
}

}
