use vstd::std_specs::iter::IteratorSpec;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn control_scalar(scalar: char) -> bool {
    let code = scalar as u32;
    code < 32 || 127 <= code < 160
}

pub open spec fn acp_model_id_rule(model: &str, allowed: bool) -> bool {
    let scalars = model@;
    allowed <==> (1 <= model.spec_bytes().len() <= 256
        && scalars.len() > 0
        && !scalars.first().is_whitespace()
        && !scalars.last().is_whitespace()
        && forall|index: int| 0 <= index < scalars.len() ==> !control_scalar(#[trigger] scalars[index]))
}

pub open spec fn effort_option_matches(option: EffortOption, requested: &str) -> bool {
    same_text(option.0, "reasoning_effort") && same_text(option.1, requested)
}

pub open spec fn same_text(observed: Option<&str>, expected: &str) -> bool {
    observed is Some && observed.unwrap()@ == expected@
}

#[verifier::prophetic]
pub open spec fn acp_effort_ack_rule<'a, I: Iterator<Item = EffortOption<'a>>>(
    options: I, requested: &str, confirmed: bool,
) -> bool {
    let rows = options.remaining();
    confirmed <==> exists|index: int| 0 <= index < rows.len()
        && effort_option_matches(#[trigger] rows[index], requested)
}

pub open spec fn acp_model_reply_rule(observed: ModelObservation, action: ModelReply) -> bool {
    match action {
        ModelReply::SetEffort => observed is Acknowledged,
        ModelReply::Unsupported => observed is Rejected,
        ModelReply::Propagate => observed is Failed,
    }
}

pub open spec fn acp_instruction_payload_rule(bytes: &[u8], allowed: bool) -> bool {
    allowed <==> (bytes@.len() <= 32768 && !bytes@.contains(0))
}

pub open spec fn acp_instruction_support_rule(supported: bool, action: InstructionSupport) -> bool {
    action is Supported <==> supported
}

pub open spec fn acp_instruction_error_prefix_rule(
    refusal: InstructionRefusal, checked: Option<&str>,
) -> bool {
    let expected = match refusal {
        InstructionRefusal::Rejected(detail) if instruction_method_prefix(detail.spec_bytes()) => Some(detail),
        _ => None,
    };
    checked == expected
}

pub open spec fn instruction_method_prefix(detail: Seq<u8>) -> bool {
    let prefix = b"cma/agent-instructions: "@;
    prefix.len() <= detail.len() && detail.take(prefix.len() as int) =~= prefix
}

pub open spec fn acp_instruction_prefix_bytes_rule(detail: &[u8], matched: bool) -> bool {
    matched <==> instruction_method_prefix(detail@)
}

pub open spec fn acp_legacy_instruction_error_rule(error: InstructionError, reload: bool) -> bool {
    reload <==> ((error.fields, error.code, error.data_fields) == (Some(3usize), Some(-32603i64), Some(1usize))
        && same_text(error.message, "Internal error")
        && same_text(error.details, "Cannot read properties of undefined (reading 'replace')"))
}

pub open spec fn acp_instruction_ack_rule(
    reply: InstructionAck, session: &str, digest: &str, confirmed: bool,
) -> bool {
    confirmed <==> (reply.applied == Some(true)
        && same_text(reply.session, session) && same_text(reply.digest, digest))
}

pub open spec fn acp_instruction_decoder_rule<P>(
    json: Option<&str>, pool: Option<P>, decoder: InstructionDecoder<'_, P>,
) -> bool {
    (decoder is Ignore && json is None)
        || (decoder matches InstructionDecoder::Pooled { pool: original_pool, json: original_json }
            && json == Some(original_json) && pool == Some(original_pool))
        || (decoder matches InstructionDecoder::Legacy { json: original_json }
            && json == Some(original_json) && pool is None)
}

pub open spec fn acp_instruction_decode_rule<T, P, L>(
    observed: InstructionDecode<T, P, L>, step: InstructionInspection<T>,
) -> bool {
    match observed {
        InstructionDecode::Pooled(Ok(value)) => step == InstructionInspection::Inspect(value),
        InstructionDecode::Pooled(Err(error)) =>
            (step is Unavailable && error is AtCapacity)
                || (step is Ignore && error is Rejected),
        InstructionDecode::Legacy(Ok(value)) => step == InstructionInspection::Inspect(value),
        InstructionDecode::Legacy(Err(_)) => step is Ignore,
    }
}

pub open spec fn acp_mode_ack_rule(object: bool, ack: SettingsAcknowledgement) -> bool {
    (ack is Confirmed && object) || (ack is Refused && !object)
}

#[verifier::prophetic]
pub open spec fn acp_effort_reply_rule<'a, I: Iterator<Item = EffortOption<'a>>>(
    options: Option<Option<I>>, requested: &str, ack: SettingsAcknowledgement,
) -> bool {
    match options {
        Some(Some(rows)) => acp_effort_ack_rule(rows, requested, ack is Confirmed),
        _ => ack is Refused,
    }
}

}
