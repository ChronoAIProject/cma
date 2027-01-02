use cma_runtime_wire::{
    agent_sandbox::model::dns_label_rule,
    provider_finality::provider_finality_digest_rule,
};
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn pool_model_label_result(observed: Option<&str>, required: &str, result: bool) -> bool {
    result <==> (observed matches Some(label) && label@ == required@)
}

pub open spec fn recorded_pool_admission_result(
    contract: Option<&str>, bootstrap: Option<&str>, result: RecordedPoolAdmission,
) -> bool {
    let historical = contract matches Some(label) && label@ == "3"@;
    let assigned = bootstrap matches Some(label) && label@ == "1"@;
    &&& (result is CheckCurrent <==> !historical)
    &&& (result is Accept <==> historical && assigned)
    &&& (result is Refuse <==> historical && !assigned)
}

pub open spec fn pool_home_admission_result(
    canary: bool, mode: HomeVolumeMode, observed: Option<&str>, required: &str, result: PoolHomeAdmission,
) -> bool {
    let full = mode is NativeVctFullHomeV2;
    let supported = observed matches Some(label) && label@ == required@;
    &&& (result is CanaryNeedsFullHome <==> canary && !full)
    &&& (result is MissingFullHomeLabel <==> full && !supported)
    &&& (result is Accepted <==> (full && supported) || (!full && !canary))
}

pub open spec fn pool_encoding_admission_result<E>(encoded: Result<usize, E>, result: PoolEncodingAdmission) -> bool {
    &&& (result is Unencodable <==> encoded is Err)
    &&& (result is Oversized <==> (encoded matches Ok(bytes) && bytes > 65536))
    &&& (result is Accepted <==> (encoded matches Ok(bytes) && bytes <= 65536))
}

pub open spec fn pool_model_clean_prefix(uri: Seq<char>, rest: Seq<char>) -> bool {
    let consumed = uri.len() - rest.len();
    &&& 0 <= consumed <= uri.len()
    &&& rest =~= uri.skip(consumed)
    &&& forall |i: int| 0 <= i < consumed ==> !(#[trigger] uri[i]).is_whitespace()
}

pub open spec fn pool_model_whitespace_result(uri: Seq<char>, result: bool) -> bool {
    result <==> exists |i: int| 0 <= i < uri.len() && (#[trigger] uri[i]).is_whitespace()
}

pub open spec fn pool_image_admission_result(
    uri: &str, pinned: Option<(&str, &str)>, cpu: u32, memory: u32, home: &HomeVolumePolicy,
    result: PoolImageAdmission,
) -> bool {
    let image = pinned matches Some((name, digest))
        && name.spec_bytes().len() > 0 && provider_finality_digest_rule(digest.spec_bytes());
    let spec = image && uri.spec_bytes().len() <= 2048 && !pool_model_whitespace_result(uri@, true)
        && 1 <= cpu <= 1_048_576 && 1 <= memory <= 1_048_576
        && dns_label_rule(encode_utf8(home.storage_class@))
        && (home.mode is LegacySnapshot ==> dns_label_rule(encode_utf8(home.template_name@)));
    &&& (result is Unpinned <==> pinned is None)
    &&& (result is InvalidSpec <==> pinned is Some && !spec)
    &&& (result is Accepted <==> spec)
}

pub open spec fn pool_home_policy_fields(policy: &HomeVolumePolicy)
    -> (HomeVolumeMode, u32, Seq<char>, Seq<char>, Seq<char>)
{
    (policy.mode, policy.capacity_gib, policy.storage_class@, policy.template_name@, policy.template_generation@)
}

pub open spec fn pool_home_policy_matches_result(left: &HomeVolumePolicy, right: &HomeVolumePolicy, result: bool) -> bool {
    result <==> pool_home_policy_fields(left) == pool_home_policy_fields(right)
}

pub open spec fn pool_claim_binding_valid(fields: PoolClaimAdmission<'_>) -> bool {
    &&& fields.generation > 0
    &&& pool_home_policy_fields(fields.request_home) == pool_home_policy_fields(fields.template_home)
    &&& provider_finality_digest_rule(fields.config_digest.spec_bytes())
    &&& dns_label_rule(fields.service_account.spec_bytes())
    &&& (fields.runtime_class matches Some(class) ==> dns_label_rule(class.spec_bytes()))
}

pub open spec fn pool_claim_admission_result(fields: PoolClaimAdmission<'_>, result: bool) -> bool {
    result <==> {
        &&& pool_claim_binding_valid(fields)
        &&& forall |i: int| 0 <= i < fields.pull_secrets@.len() ==>
            dns_label_rule(encode_utf8((#[trigger] fields.pull_secrets@[i])@))
        &&& fields.resource_labels@.len() == 4
        &&& forall |i: int| 0 <= i < 4 ==> dns_label_rule((#[trigger] fields.resource_labels@[i]).spec_bytes())
    }
}

}
