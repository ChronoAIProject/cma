verus! {

pub open spec fn binding_generation_digits(bytes: Seq<u8>) -> bool {
    &&& bytes.len() > 0
    &&& b'1' <= bytes[0] <= b'9'
    &&& forall|i:int| 0 <= i < bytes.len() ==> b'0' <= #[trigger] bytes[i] <= b'9'
    &&& crate::creation_key::decimal_day_value(bytes) <= u64::MAX
}

pub open spec fn binding_generation_header_rule(
    first: Option<&[u8]>, duplicate: bool, result: Result<Option<u64>,()>,
) -> bool {
    &&& (result == Ok(None) <==> first.is_none())
    &&& (result == Err(()) <==> first.is_some() && (duplicate || !binding_generation_digits(first.unwrap()@)))
    &&& (first.is_some() && !duplicate && binding_generation_digits(first.unwrap()@)
        ==> result is Ok && result->Ok_0.is_some()
            && result->Ok_0.unwrap() as int == crate::creation_key::decimal_day_value(first.unwrap()@))
}

pub open spec fn binding_slug_byte(byte: u8) -> bool {
    b'a' <= byte <= b'z' || b'0' <= byte <= b'9' || byte == b'_'
}

pub open spec fn binding_advertisement_rule(
    version: u16, slug: Seq<u8>, parsed: Option<(&str,usize,bool,bool)>, result: bool,
) -> bool {
    result <==> version == 1 && 1 <= slug.len() <= 32
        && (forall|i:int| 0 <= i < slug.len() ==> binding_slug_byte(#[trigger] slug[i]))
        && parsed.is_some() && (parsed.unwrap().0@ == "http"@ || parsed.unwrap().0@ == "https"@)
        && parsed.unwrap().1 == 0 && !parsed.unwrap().2 && !parsed.unwrap().3
}

pub open spec fn binding_gateway_rule(expected: Option<&str>, advertised: &str, aliases: Seq<&str>, result: bool) -> bool {
    result <==> expected.is_none() || expected.unwrap()@ == advertised@
        || exists|i:int| 0 <= i < aliases.len() && (#[trigger] aliases[i])@ == advertised@
}

pub open spec fn binding_conversation_byte(byte: u8) -> bool {
    b'A' <= byte <= b'Z' || b'a' <= byte <= b'z' || b'0' <= byte <= b'9' || byte == b'_' || byte == b'-'
}

pub open spec fn binding_conversation_shape(value: Seq<u8>) -> bool {
    8 <= value.len() <= 128 && forall|i:int| 0 <= i < value.len() ==> binding_conversation_byte(#[trigger] value[i])
}

pub open spec fn binding_conversation_id_rule(value: Seq<u8>, result: bool) -> bool {
    result <==> binding_conversation_shape(value)
}

pub open spec fn binding_conflict(readiness: BindingReadiness, current: u64, requested: Option<u64>, guarded: bool) -> bool {
    readiness == BindingReadiness::Provisioning
        || requested.is_some() && requested.unwrap() != current
        || requested.is_none() && guarded
}

pub open spec fn binding_attach_rule(
    existing_agent: bool, source_user: bool, readiness: BindingReadiness,
    current: u64, requested: Option<u64>, guarded: bool,
    conversation: Seq<u8>, result: BindingConversationAction,
) -> bool {
    let transport = !existing_agent && source_user;
    let conflict = binding_conflict(readiness,current,requested,guarded);
    let ready = readiness == BindingReadiness::Ready;
    &&& (result == BindingConversationAction::Domain <==> !transport)
    &&& (result == BindingConversationAction::Conflict <==> transport && conflict)
    &&& (result == BindingConversationAction::Unavailable <==> transport && !conflict && !ready)
    &&& (result == BindingConversationAction::Transport <==> transport && !conflict && ready && binding_conversation_shape(conversation))
    &&& (result == BindingConversationAction::InvalidIdentifier <==> transport && !conflict && ready && !binding_conversation_shape(conversation))
}

pub open spec fn binding_remove_rule(existing_agent: bool, source_user: bool, conversation: Seq<u8>, result: BindingRemovalAction) -> bool {
    &&& (result == BindingRemovalAction::Domain <==> existing_agent || !source_user)
    &&& (result == BindingRemovalAction::Transport <==> !existing_agent && source_user && binding_conversation_shape(conversation))
    &&& (result == BindingRemovalAction::InvalidIdentifier <==> !existing_agent && source_user && !binding_conversation_shape(conversation))
}

pub open spec fn binding_replay_rule(created: bool, stored: Seq<u8>, result: (u16,ConversationIdSource)) -> bool {
    let internal = stored.len() >= 4 && stored.take(4) == seq![b'i',b'n',b'c',b'_'];
    &&& (created ==> result.0 == 201)
    &&& (!created ==> result.0 == 200)
    &&& (result.1 == ConversationIdSource::Requested <==> internal)
    &&& (result.1 == ConversationIdSource::Stored <==> !internal)
}

pub open spec fn binding_target_rule<T,N>(agent: Option<T>, configured: Option<N>, result: BindingTargetPlan<T,N>) -> bool {
    &&& (agent.is_some() ==> result == BindingTargetPlan::Existing(agent.unwrap()))
    &&& (agent.is_none() ==> result == BindingTargetPlan::Profile(configured))
}

pub open spec fn binding_result_rule<T,E>(observed: Result<T,E>, status: u16, result: Result<(u16,T),E>) -> bool {
    &&& (observed is Ok ==> result == Ok((status,observed->Ok_0)))
    &&& (observed is Err ==> result == Err(observed->Err_0))
}

pub open spec fn binding_state_rule<T>(state: BindingStatus<T>, result: (&str,Option<T>)) -> bool {
    &&& (state is Provisioning ==> result == ("provisioning",None))
    &&& (state is Ready ==> result == ("ready",None))
    &&& (state is Retired ==> result == ("retired",None))
    &&& (match state { BindingStatus::Failed(reason) => result == ("failed",Some(reason)), _ => true })
}

pub open spec fn conversation_state_rule(state: ConversationStatus, result: &str) -> bool {
    &&& (state is Provisioning ==> result == "provisioning")
    &&& (state is Ready ==> result == "ready")
    &&& (state is Failed ==> result == "failed")
    &&& (state is Retiring ==> result == "retiring")
    &&& (state is Retired ==> result == "retired")
}

pub open spec fn binding_failure_rule(reason: BindingFailure, result: BindingFailureReply) -> bool {
    &&& (match reason { BindingFailure::Reset(code) => result == BindingFailureReply::Problem(409,code,false), _ => true })
    &&& (reason is AdmissionPaused ==> result is Pause)
    &&& (reason is GlobalCapacity ==> result is Capacity)
    &&& (reason is Forbidden ==> result == BindingFailureReply::Problem(403,"forbidden",false))
    &&& (reason is NotFound ==> result == BindingFailureReply::Problem(404,"binding_not_found",false))
    &&& (reason is Invalid ==> result == BindingFailureReply::Problem(400,"invalid_binding",false))
    &&& (reason is Conflict ==> result == BindingFailureReply::Problem(409,"binding_not_ready",false))
    &&& (reason is SkillVersion ==> result == BindingFailureReply::Problem(409,"binding_skill_version_update_unsupported",false))
    &&& (reason is Reconfigure ==> result == BindingFailureReply::Problem(409,"binding_reconfiguration_unsupported",false))
    &&& (reason is ResourcesUnavailable ==> result == BindingFailureReply::Problem(409,"binding_resources_unavailable",false))
    &&& (reason is Unavailable ==> result == BindingFailureReply::Problem(503,"binding_unavailable",true))
}


pub open spec fn binding_operation_header_rule(count:usize,first:Option<&str>,result:Result<&str,()>) -> bool {
    &&& (count != 1 ==> result == Err(()))
    &&& (count == 1 && first.is_some() ==> result == Ok(first.unwrap()))
    &&& (count == 1 && first.is_none() ==> result == Ok(""))
}

pub open spec fn binding_owner_rule<T>(organization:bool,owner:T,result:BindingOwner<T>) -> bool {
    &&& (organization ==> result == BindingOwner::Organization(owner))
    &&& (!organization ==> result == BindingOwner::Person(owner))
}

pub open spec fn binding_reset_mode_rule(receipt_only:bool,result:BindingResetMode) -> bool {
    &&& (receipt_only ==> result == BindingResetMode::Receipt)
    &&& (!receipt_only ==> result == BindingResetMode::Reset)
}

pub open spec fn binding_reset_result_rule<T,E>(observed:Result<Option<T>,E>,result:Result<(u16,Option<T>),E>) -> bool {
    &&& (observed is Ok && observed->Ok_0.is_some() ==> result == Ok((200,observed->Ok_0)))
    &&& (observed is Ok && observed->Ok_0.is_none() ==> result == Ok((204,None)))
    &&& (observed is Err ==> result == Err(observed->Err_0))
}

pub open spec fn binding_preparation_version_rule(version:u16,result:bool) -> bool {
    result <==> version == 1
}

pub open spec fn binding_preparation_admission_rule(gateway:bool,provider:bool,enabled:bool,result:PreparationAdmission) -> bool {
    &&& (result == PreparationAdmission::Allowed <==> gateway && provider && enabled)
    &&& (result == PreparationAdmission::Forbidden <==> !gateway || !provider)
    &&& (result == PreparationAdmission::Disabled <==> gateway && provider && !enabled)
}

pub open spec fn binding_preparation_key_rule(version:u16,count:usize,operation:Option<&str>,header:Option<&str>,result:bool) -> bool {
    result <==> version == 1 && count == 1 &&
        ((operation.is_none() && header.is_none()) ||
        (operation.is_some() && header.is_some() && operation.unwrap()@ == header.unwrap()@))
}

pub open spec fn binding_inspection_advice_rule<R>(reason:Option<R>,result:(bool,Option<R>)) -> bool {
    &&& (result.0 <==> reason.is_none())
    &&& result.1 == reason
}

pub open spec fn binding_preparation_fingerprint_rule<R,D,E>(receipt:R,observed:Result<D,E>,result:Result<(R,D),()>) -> bool {
    &&& (observed is Ok ==> result == Ok((receipt,observed->Ok_0)))
    &&& (observed is Err ==> result == Err(()))
}

}
