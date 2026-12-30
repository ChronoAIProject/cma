use cma_runtime_wire::agent_sandbox::model::dns_label_rule;
use cma_sandbox_contract::native_pool::{
    NativePoolMember, unique_member_names, valid_cleanup_member, valid_cleanup_members,
};


verus! {

pub fn check_cleanup_member_identity(name: String, pod: String, pvc: Option<String>) {
    let member = NativePoolMember::new(name, pod, pvc);
    assert(member.name@ == name@); // checks cleanup_member_identity with check_cleanup_member_identity in boundary::native_pool::cleanup_preserves_authority_and_refuses_invalid_data_before_repeated_names
    assert(member.uid@ == pod@);
    assert(member.pvc_uid == pvc);
    let example = NativePoolMember::new("member".to_string(), "pod".to_string(), Some("pvc".to_string()));
    assert(example.name@ == "member"@ && example.uid@ == "pod"@);
    assert(example.pvc_uid is Some && example.pvc_uid->Some_0@ == "pvc"@);
}


pub fn check_cleanup_member_labels(member: &NativePoolMember) {
    let allowed = valid_cleanup_member(member);
    assert(allowed <==> (
        dns_label_rule(vstd::utf8::encode_utf8(member.name@))
        && dns_label_rule(vstd::utf8::encode_utf8(member.uid@))
        && (match member.pvc_uid {
            None => true,
            Some(uid) => dns_label_rule(vstd::utf8::encode_utf8(uid@)),
        })
    )); // checks cleanup_member_labels with check_cleanup_member_labels in boundary::native_pool::cleanup_preserves_authority_and_refuses_invalid_data_before_repeated_names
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
        assert((forall |i: int| 0 <= i < 16 ==> member_grammar(#[trigger] members@[i])) ==> allowed); // checks cleanup_members with check_cleanup_members in boundary::native_pool::cleanup_preserves_authority_and_refuses_invalid_data_before_repeated_names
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
            assert(cleanup_name_matches(members@, 1, 0)); // checks cleanup_names_distinct with check_cleanup_names_distinct in boundary::native_pool::cleanup_preserves_authority_and_refuses_invalid_data_before_repeated_names
            assert(!cleanup_name_new(members@, 1, 1));
            assert(!distinct);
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

}
