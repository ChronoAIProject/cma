use cma_runtime_wire::agent_sandbox::model::dns_label_rule;
use cma_sandbox_contract::native_pool::{
    NativeClaimAuthority, NativePoolMember, native_claim_authority_result, unique_member_names, valid_cleanup_member, valid_cleanup_members,
};
use vstd::prelude::*;

verus! {

pub fn check_cleanup_member_identity(name: String, pod: String, pvc: Option<String>) {
    let member = NativePoolMember::new(name, pod, pvc);
    let ghost exact = member.name@ == name@ && member.uid@ == pod@ && member.pvc_uid == pvc;
    assert(exact); // checks cleanup_member_identity with native_pool_client::check_cleanup_member_identity in boundary::native_pool::cleanup_preserves_authority_and_refuses_invalid_data_before_repeated_names
    let example = NativePoolMember::new("member".to_string(), "pod".to_string(), Some("pvc".to_string()));
    assert(example.name@ == "member"@ && example.uid@ == "pod"@);
    assert(example.pvc_uid is Some && example.pvc_uid->Some_0@ == "pvc"@);
}


pub fn check_cleanup_member_labels(member: &NativePoolMember) {
    let allowed = valid_cleanup_member(member);
    let ghost exact = allowed <==> member_grammar(*member);
    assert(exact); // checks cleanup_member_labels with native_pool_client::check_cleanup_member_labels in boundary::native_pool::cleanup_preserves_authority_and_refuses_invalid_data_before_repeated_names
}

pub open spec fn member_grammar(member: NativePoolMember) -> bool {
    &&& dns_label_rule(vstd::utf8::encode_utf8(member.name@))
    &&& dns_label_rule(vstd::utf8::encode_utf8(member.uid@))
    &&& match member.pvc_uid {
        Some(uid) => dns_label_rule(vstd::utf8::encode_utf8(uid@)),
        None => true,
    }
}

pub fn check_cleanup_members<Request>(claim: Option<&Request>, members: &[NativePoolMember]) {
    let allowed = valid_cleanup_members(claim, members);
    if members.len() == 16 && claim.is_some() {
        assert((forall |i: int| 0 <= i < 16 ==> member_grammar(#[trigger] members@[i])) ==> allowed); // checks cleanup_members with native_pool_client::check_cleanup_members in boundary::native_pool::cleanup_preserves_authority_and_refuses_invalid_data_before_repeated_names
    }
    if members.len() == 0 {
        assert(allowed);
    }
    if members.len() > 16 || (members.len() != 0 && claim.is_none()) {
        assert(!allowed);
    }
    if allowed {
        assert forall |index: int| 0 <= index < members.len() implies
            dns_label_rule(vstd::utf8::encode_utf8((#[trigger] members@[index]).name@))
        by {}
    }
}

pub fn check_cleanup_names_distinct(members: &[NativePoolMember]) {
    use cma_sandbox_contract::native_pool::{cleanup_name_new, cleanup_name_matches};
    let distinct = unique_member_names(members);
    if members.len() >= 2 {
        if members[0].name.as_str() == members[1].name.as_str() {
            assert(cleanup_name_matches(members@, 1, 0));
            assert(!cleanup_name_new(members@, 1, 1));
            assert(!distinct); // checks cleanup_names_distinct with native_pool_client::check_cleanup_names_distinct in boundary::native_pool::cleanup_preserves_authority_and_refuses_invalid_data_before_repeated_names
        }
    }
    if distinct {
        assert forall |i: int, j: int| 0 <= i < j < members.len() implies
            (#[trigger] members@[i].name@) != (#[trigger] members@[j].name@)
        by {
            assert(cleanup_name_new(members@, j, j));
            assert(!cleanup_name_matches(members@, j, i));
        }
    }
}


pub fn check_native_claim_authority(authority: NativeClaimAuthority<'_>)
    requires native_claim_authority_result(authority, true),
{
    use cma_sandbox_contract::native_pool::native_claim_authority_valid;
    let exact = native_claim_authority_valid(authority);
    let missing_generation = native_claim_authority_valid(NativeClaimAuthority { generation: 0, ..authority });
    assert(exact && !missing_generation); // checks native_claim_authority_result with native_pool_client::check_native_claim_authority in boundary::native_pool::native_claim_reuses_only_the_exact_home_and_provider_labels
}

}
