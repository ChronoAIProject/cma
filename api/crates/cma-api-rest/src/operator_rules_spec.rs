verus! {

pub open spec fn operator_service_rule<S, E>(
    authority: Result<(), E>, service: Option<S>, result: Result<S, OperatorServiceError<E>>,
) -> bool {
    &&& (authority is Err ==> result == Err(OperatorServiceError::Authority(authority->Err_0)))
    &&& (result == Err(OperatorServiceError::Unavailable) <==> authority is Ok && service.is_none())
    &&& (result is Ok <==> authority is Ok && service.is_some())
    &&& (result is Ok ==> result->Ok_0 == service.unwrap())
}

pub open spec fn operator_body_rule<B, E, BE>(
    authority: Result<(), E>, body: Result<B, BE>, result: Result<B, OperatorBodyError<E, BE>>,
) -> bool {
    &&& (authority is Err ==> result == Err(OperatorBodyError::Authority(authority->Err_0)))
    &&& (authority is Ok && body is Err ==> result == Err(OperatorBodyError::Body(body->Err_0)))
    &&& (result is Ok <==> authority is Ok && body is Ok)
    &&& (result is Ok ==> result->Ok_0 == body->Ok_0)
}

pub open spec fn operator_keyed_rule<K, B, S, E, KE, BE>(
    authority: Result<(), E>, key: Result<K, KE>, body: Result<B, BE>, service: Option<S>,
    result: Result<(K, B, S), OperatorKeyedError<E, KE, BE>>,
) -> bool {
    &&& (authority is Err ==> result == Err(OperatorKeyedError::Authority(authority->Err_0)))
    &&& (authority is Ok && key is Err ==> result == Err(OperatorKeyedError::Key(key->Err_0)))
    &&& (authority is Ok && key is Ok && body is Err ==> result == Err(OperatorKeyedError::Body(body->Err_0)))
    &&& (result == Err(OperatorKeyedError::Unavailable) <==> authority is Ok && key is Ok && body is Ok && service.is_none())
    &&& (result is Ok <==> authority is Ok && key is Ok && body is Ok && service.is_some())
    &&& (result is Ok ==> result->Ok_0 == (key->Ok_0, body->Ok_0, service.unwrap()))
}

pub open spec fn operator_admission_command_rule<R>(
    stopped: bool, revision: u64, reason: R, result: OperatorAdmissionCommand<R>,
) -> bool {
    &&& (stopped <==> result == OperatorAdmissionCommand::Stop { revision, reason })
    &&& (!stopped <==> result == OperatorAdmissionCommand::Resume { revision, reason })
}

pub open spec fn sandbox_event_page_rule(after: Option<u64>, limit: Option<u16>, result: Option<(u64, u16)>) -> bool {
    &&& (result.is_none() <==> limit.is_some() && !(1 <= limit.unwrap() <= 200))
    &&& (result.is_some() ==> result.unwrap().0 == if after.is_some() { after.unwrap() } else { 0 })
    &&& (result.is_some() ==> result.unwrap().1 == if limit.is_some() { limit.unwrap() } else { 200 })
}

pub open spec fn profile_retirement_rule<T>(kind: &str, id: T, result: Option<ProfileRetirement<T>>) -> bool {
    &&& (result == Some(ProfileRetirement::Agent(id)) <==> kind@ == "agent"@)
    &&& (result == Some(ProfileRetirement::Workspace(id)) <==> kind@ == "workspace"@)
    &&& (result == Some(ProfileRetirement::Sandbox(id)) <==> kind@ == "sandbox"@)
    &&& (result.is_none() <==> kind@ != "agent"@ && kind@ != "workspace"@ && kind@ != "sandbox"@)
}

pub open spec fn optional_operator_key_rule(value: Option<&[u8]>, result: bool) -> bool {
    result <==> value.is_none() || (1 <= value.unwrap()@.len() <= 128
        && forall|i: int| 0 <= i < value.unwrap()@.len() ==> 33 <= #[trigger] value.unwrap()@[i] <= 126)
}


pub open spec fn operator_write_status_rule(accepted: bool, result: u16) -> bool {
    &&& (accepted ==> result == 202)
    &&& (!accepted ==> result == 200)
}

}
