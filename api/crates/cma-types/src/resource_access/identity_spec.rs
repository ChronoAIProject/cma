verus! {
// Attribution never grants authority. Padding is allowed on the subject,
// but not on an API delegation, which must also be free of Unicode controls.
pub open spec fn ordinary_result(kind: ActorKind, subject: usize,
                                 delegation: Option<Delegation>, answer: bool) -> bool {
    answer == (subject > 0 && (kind == ActorKind::Human || (kind == ActorKind::Api
        && match delegation {
            None => true,
            Some(d) => 1 <= d.bytes <= 256 && d.trimmed == d.bytes && !d.controls,
        })))
}

pub open spec fn actor_attribution_fields(
    actor: &ResourceActor,
    result: (ActorKind, Option<&SubjectId>, Option<&str>),
) -> bool {
    let (kind, subject, delegation) = result;
    match actor {
        ResourceActor::Human { subject: input } => kind is Human && subject == Some(input) && delegation.is_none(),
        ResourceActor::Api { subject: input, delegation_id } => {
            &&& kind is Api && subject == Some(input)
            &&& match (delegation_id, delegation) {
                (None, None) => true,
                (Some(text), Some(output)) => text@ == output@,
                _ => false,
            }
        },
        ResourceActor::Trigger { subject: input, .. } => kind is Trigger && subject == Some(input) && delegation.is_none(),
        ResourceActor::Channel { .. } => kind is Channel && subject.is_none() && delegation.is_none(),
    }
}
}

verus! {

pub open spec fn valid_delegation(id: Seq<char>) -> bool {
    &&& 1 <= vstd::utf8::encode_utf8(id).len() <= 256
    &&& crate::text::no_edge_whitespace(id)
    &&& !crate::text::has_control(id)
}

pub open spec fn ordinary_subject_spec(actor: &ResourceActor) -> Option<&SubjectId> {
    match actor {
        ResourceActor::Human { subject } if crate::text::has_non_whitespace(subject.0@) => Some(subject),
        ResourceActor::Api { subject, delegation_id } if crate::text::has_non_whitespace(subject.0@)
            && (delegation_id.is_none() || valid_delegation((delegation_id->Some_0)@)) => Some(subject),
        _ => None,
    }
}

}
