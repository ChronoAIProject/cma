use vstd::string::StringSliceAdditionalSpecFns;

use super::{event_result, payload_checks_ready};

verus! {

pub open spec fn runtime_reference_text(reference: &str, rendered: Seq<char>) -> bool {
    rendered =~= "\n\nevent_ref: "@ + reference@
}

pub open spec fn external_event_key_fields(
    authority: &str,
    conversation: &str,
    event: &str,
    inputs: (&str, &str, &str),
) -> bool {
    &&& inputs.0@ == authority@
    &&& inputs.1@ == conversation@
    &&& inputs.2@ == event@
}

pub open spec fn external_event_length(field: ExternalEventField, bytes: usize, allowed: bool) -> bool {
    &&& (field is Identifier) ==> allowed == (bytes <= 512)
    &&& (field is Reference) ==> allowed == (bytes <= 4096)
    &&& (field is Payload) ==> allowed == (bytes <= 1_048_576)
}

pub open spec fn event_control_scalar(value: char) -> bool {
    let code = value as u32;
    code < 32 || (127 <= code && code < 160)
}

pub open spec fn event_text_prefix(text: Seq<char>, rest: Seq<char>, nonblank: bool) -> bool {
    let consumed = text.len() - rest.len();
    &&& consumed >= 0
    &&& rest =~= text.skip(consumed)
    &&& forall|i: int| 0 <= i < consumed ==> !event_control_scalar(text[i])
    &&& nonblank == (exists|i: int| 0 <= i < consumed && !text[i].is_whitespace())
}

pub open spec fn event_text(field: ExternalEventField, value: &str, accepted: bool) -> bool {
    let len = value.spec_bytes().len();
    let limit = match field {
        ExternalEventField::Identifier => 512int,
        ExternalEventField::Reference => 4096int,
        ExternalEventField::Payload => 1_048_576int,
    };
    let nonblank = exists|i: int| 0 <= i < value@.len() && !value@[i].is_whitespace();
    let clean = forall|i: int| 0 <= i < value@.len() ==> !event_control_scalar(value@[i]);
    &&& accepted ==> len <= limit && nonblank && clean
    &&& len <= limit && nonblank && clean ==> accepted
}

pub open spec fn event_fields_valid(text: &EventText<'_>) -> bool {
    let identifier = ExternalEventField::Identifier;
    let provider_ok = match text.provider {
        Some(value) => event_text(identifier, value, true),
        None => true,
    };
    event_text(identifier, text.source, true) && provider_ok
        && event_text(identifier, text.conversation, true) && event_text(identifier, text.event, true)
        && event_text(ExternalEventField::Reference, text.reference, true)
}

}
