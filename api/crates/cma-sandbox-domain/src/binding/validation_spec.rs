use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn binding_lifecycle_rule(facts: Lifecycle, accepted: bool) -> bool {
    let versioned = facts.revision > 0 && facts.generation > 0
        && (facts.level == 1 || facts.level == 2);
    let chronological = exists |created: u64, updated: u64|
        facts.timestamps == Some((created, updated)) && created <= updated;
    let earlier = forall |generation: u64| facts.previous == Some(generation)
        ==> generation < facts.generation;
    let borrowed = match facts.borrowed_agent {
        None => true,
        Some((agent, worktree)) => agent@.len() > 0 && worktree@.len() > 0
            && facts.level == 1 && facts.previous is None
            && (facts.state is Ready || facts.state is Retired)
            && (facts.work is Idle || facts.work is RetireCurrentConversations),
    };
    let settled = facts.state is Ready ==> facts.work is Idle && facts.previous is None;
    let provisionable = facts.state is Provisioning ==> !(facts.work is Idle) && facts.has_environment;
    accepted == (versioned && chronological && earlier && borrowed && settled && provisionable)
}

pub open spec fn binding_id_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == 45 || byte == 95
}

pub open spec fn binding_identifier(value: &str, minimum: usize) -> bool {
    let bytes = value.spec_bytes();
    minimum <= bytes.len() <= 128
        && forall |i: int| 0 <= i < bytes.len() ==> binding_id_byte(#[trigger] bytes[i])
}

pub open spec fn binding_id_shape(value: &str, minimum: usize, result: bool) -> bool {
    result == binding_identifier(value, minimum)
}

pub open spec fn binding_digest_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn binding_digest_shape(value: &str, result: bool) -> bool {
    let bytes = value.spec_bytes();
    result == (bytes.len() == 64
        && forall |i: int| 0 <= i < bytes.len() ==> binding_digest_byte(#[trigger] bytes[i]))
}

pub open spec fn tagged_binding_digest_prefix() -> Seq<u8> {
    seq![b's', b'h', b'a', b'2', b'5', b'6', b':']
}

pub open spec fn tagged_binding_digest_rule(bytes: Seq<u8>, valid: bool) -> bool {
    valid == (bytes.len() == 71 && tagged_binding_digest_prefix().is_prefix_of(bytes)
        && forall|i: int| 7 <= i < bytes.len() ==> binding_digest_byte(#[trigger] bytes[i]))
}

pub open spec fn provider_binding_identity_rule(identity: ProviderBindingIdentity, result: bool) -> bool {
    let linked_profile = (identity.owner@, identity.retained_digest@)
        == (identity.profile_owner@, identity.profile_digest@);
    result == (binding_identifier(identity.binding, 1) && identity.manager@.len() > 0
        && identity.owner@.len() > 0 && linked_profile && binding_digest_shape(identity.key_digest, true))
}

pub open spec fn conversation_identity_rule(identity: ConversationIdentity, result: bool) -> bool {
    let complete_hierarchy = identity.owner@.len() > 0 && identity.sandbox@.len() > 0
        && identity.workspace@.len() > 0 && identity.agent@.len() > 0 && identity.worktree@.len() > 0;
    let chronology = exists |created: u64, updated: u64|
        identity.timestamps == Some((created, updated)) && created <= updated;
    result == (binding_identifier(identity.binding, 1) && binding_identifier(identity.conversation, 8)
        && identity.generation > 0 && identity.revision > 0 && complete_hierarchy && chronology)
}

}
