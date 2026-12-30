verus! {

pub open spec fn channel_actor_control(scalar: char) -> bool {
    let code = scalar as u32;
    code < 32 || 127 <= code < 160
}

pub open spec fn acceptable_channel_actor_text(text: Seq<char>) -> bool {
    &&& vstd::utf8::encode_utf8(text).len() <= 256
    &&& exists |i: int| 0 <= i < text.len() && !(#[trigger] text[i]).is_whitespace()
    &&& forall |i: int| 0 <= i < text.len() ==> !channel_actor_control(#[trigger] text[i])
}

pub open spec fn channel_actor_text_rule(value: &str, result: bool) -> bool {
    result == acceptable_channel_actor_text(value@)
}

pub open spec fn retained_channel_actor_rule(actor: &ResourceActor, result: bool) -> bool {
    let admitted = match actor {
        ResourceActor::Human { subject } => acceptable_channel_actor_text(subject.0@),
        ResourceActor::Api { subject, delegation_id } =>
            acceptable_channel_actor_text(subject.0@) && match delegation_id {
                Some(delegation) => acceptable_channel_actor_text(delegation@),
                None => true,
            },
        ResourceActor::Channel { bridge_id, grant_id, platform, chat_id, sender_id } =>
            acceptable_channel_actor_text(bridge_id@)
                && acceptable_channel_actor_text(grant_id@)
                && acceptable_channel_actor_text(platform@)
                && acceptable_channel_actor_text(chat_id@)
                && acceptable_channel_actor_text(sender_id@),
        ResourceActor::Trigger { .. } => false,
    };
    result == admitted
}

}
