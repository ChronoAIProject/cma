use cma_api_rest::operator_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_operator_service(authority: Result<(), u8>, service: Option<u16>) {
    let result = operator_service(authority, service);
    assert(authority is Err ==> result == Err(OperatorServiceError::Authority(authority->Err_0))); // checks operator_service_rule with operator_client::check_operator_service in operator_admission_precedes_key_body_and_service_observations
    assert(authority is Ok && service.is_none() ==> result == Err(OperatorServiceError::Unavailable));
    assert(authority is Ok && service.is_some() ==> result == Ok(service.unwrap()));
    let accepted = operator_service(Ok::<(),u8>(()), Some(45u16));
    let refused = operator_service(Err(9u8), None::<u16>);
    assert(accepted == Ok(45) && refused == Err(OperatorServiceError::Authority(9)));
}

pub fn check_operator_body(authority: Result<(), u8>, body: Result<u16, u8>) {
    let result = operator_body(authority, body);
    assert(authority is Err ==> result == Err(OperatorBodyError::Authority(authority->Err_0))); // checks operator_body_rule with operator_client::check_operator_body in operator_admission_precedes_key_body_and_service_observations
    assert(authority is Ok && body is Err ==> result == Err(OperatorBodyError::Body(body->Err_0)));
    let accepted = operator_body(Ok::<(),u8>(()), Ok::<u16,u8>(45));
    let refused = operator_body(Err(9u8), Err::<u16,u8>(10));
    assert(accepted == Ok(45) && refused == Err(OperatorBodyError::Authority(9)));
}

pub fn check_operator_keyed(authority: Result<(), u8>, key: Result<u16, u8>, body: Result<u32, u8>, service: Option<u64>) {
    let result = operator_keyed(authority, key, body, service);
    assert(authority is Err ==> result == Err(OperatorKeyedError::Authority(authority->Err_0))); // checks operator_keyed_rule with operator_client::check_operator_keyed in operator_admission_precedes_key_body_and_service_observations
    assert(authority is Ok && key is Err ==> result == Err(OperatorKeyedError::Key(key->Err_0)));
    assert(authority is Ok && key is Ok && body is Err ==> result == Err(OperatorKeyedError::Body(body->Err_0)));
    let accepted = operator_keyed(Ok::<(),u8>(()), Ok::<u16,u8>(45), Ok::<u32,u8>(67), Some(890u64));
    let refused = operator_keyed(Ok::<(),u8>(()), Err::<u16,u8>(3), Err::<u32,u8>(4), None::<u64>);
    assert(accepted == Ok((45,67,890)) && refused == Err(OperatorKeyedError::Key(3)));
}

pub fn check_admission_command(stopped: bool, revision: u64, reason: u16) {
    let result = operator_admission_command(stopped, revision, reason);
    assert(stopped ==> result == OperatorAdmissionCommand::Stop { revision, reason }); // checks operator_admission_command_rule with operator_client::check_admission_command in operator_admission_precedes_key_body_and_service_observations
    assert(!stopped ==> result == OperatorAdmissionCommand::Resume { revision, reason });
    let stop = operator_admission_command(true, 55, 33u16);
    let resume = operator_admission_command(false, 56, 34u16);
    assert(stop == OperatorAdmissionCommand::Stop { revision:55, reason:33 });
    assert(resume == OperatorAdmissionCommand::Resume { revision:56, reason:34 });
}

pub fn check_sandbox_event_page(after: Option<u64>, limit: Option<u16>) {
    let result = sandbox_event_page(after, limit);
    assert(limit.is_none() ==> result.is_some() && result.unwrap().1 == 200); // checks sandbox_event_page_rule with operator_client::check_sandbox_event_page in operator_admission_precedes_key_body_and_service_observations
    assert(limit.is_some() && (limit.unwrap() == 0 || limit.unwrap() > 200) ==> result.is_none());
    let accepted = sandbox_event_page(Some(22), Some(200));
    let refused = sandbox_event_page(Some(22), Some(201));
    assert(accepted == Some((22, 200)) && refused.is_none());
}

pub fn check_profile_retirement(kind: &str, id: u16) {
    let result = profile_retirement(kind, id);
    assert(kind@ == "agent"@ ==> result == Some(ProfileRetirement::Agent(id))); // checks profile_retirement_rule with operator_client::check_profile_retirement in operator_admission_precedes_key_body_and_service_observations
    assert(kind@ == "sandbox"@ ==> result == Some(ProfileRetirement::Sandbox(id)));
    proof {
        reveal_strlit("agent");
        reveal_strlit("workspace");
        reveal_strlit("sandbox");
        reveal_strlit("unknown");
    }
    let accepted = profile_retirement("workspace", 257u16);
    let refused = profile_retirement("unknown", 257u16);
    assert(accepted == Some(ProfileRetirement::Workspace(257)) && refused.is_none());
}

pub fn check_optional_operator_key(value: Option<&[u8]>) {
    let result = optional_operator_key(value);
    assert(value.is_none() ==> result); // checks optional_operator_key_rule with operator_client::check_optional_operator_key in operator_admission_precedes_key_body_and_service_observations
    assert(value.is_some() && result ==> 1 <= value.unwrap()@.len() <= 128);
    let accepted = optional_operator_key(Some(&[b'!', b'~']));
    let refused = optional_operator_key(Some(&[b' ']));
    assert(accepted && !refused);
}


pub fn check_operator_write_status(accepted: bool) {
    let result = operator_write_status(accepted);
    assert(accepted ==> result == 202); // checks operator_write_status_rule with operator_client::check_operator_write_status in operator_admission_precedes_key_body_and_service_observations
    let settled = operator_write_status(false);
    let admitted = operator_write_status(true);
    assert(settled == 200 && admitted == 202);
}

}
