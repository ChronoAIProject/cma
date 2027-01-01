use cma_runtime_wire::agent_sandbox::model::dns_label_rule;

verus! {

pub open spec fn cleanup_member_identity(
    name: String,
    identity: String,
    storage_identity: Option<String>,
    member: NativePoolMember,
) -> bool {
    &&& member.name@ == name@
    &&& member.uid@ == identity@
    &&& member.pvc_uid == storage_identity
}


pub open spec fn cleanup_member_labels(member: &NativePoolMember) -> bool {
    &&& dns_label_rule(vstd::utf8::encode_utf8(member.name@))
    &&& dns_label_rule(vstd::utf8::encode_utf8(member.uid@))
    &&& match member.pvc_uid {
        Some(uid) => dns_label_rule(vstd::utf8::encode_utf8(uid@)),
        None => true,
    }
}

pub open spec fn cleanup_labels_prefix(members: Seq<NativePoolMember>, stop: int) -> bool {
    forall |i: int| 0 <= i < stop ==> cleanup_member_labels(&#[trigger] members[i])
}

pub open spec fn cleanup_members<Request>(claim: Option<&Request>, members: Seq<NativePoolMember>) -> bool {
    &&& (claim is Some || members.len() == 0)
    &&& members.len() <= 16
    &&& cleanup_labels_prefix(members, members.len() as int)
}

pub open spec fn cleanup_name_matches(members: Seq<NativePoolMember>, i: int, j: int) -> bool {
    members[i].name@ == members[j].name@
}

pub open spec fn cleanup_name_new(members: Seq<NativePoolMember>, index: int, stop: int) -> bool {
    forall |previous: int| 0 <= previous < stop ==>
        !(#[trigger] cleanup_name_matches(members, index, previous))
}

pub open spec fn cleanup_distinct_prefix(members: Seq<NativePoolMember>, stop: int) -> bool {
    forall |i: int| 0 <= i < stop ==> #[trigger] cleanup_name_new(members, i, i)
}

pub open spec fn cleanup_names_distinct(members: Seq<NativePoolMember>) -> bool {
    cleanup_distinct_prefix(members, members.len() as int)
}

}
