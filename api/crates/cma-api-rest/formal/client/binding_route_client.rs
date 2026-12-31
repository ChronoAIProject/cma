use cma_api_rest::binding_route_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_generation_header(first: Option<&[u8]>, duplicate: bool) {
    let result = binding_generation_header(first,duplicate);
    assert(first.is_some() && duplicate ==> result == Err(())); // checks binding_generation_header_rule with binding_route_client::check_generation_header in binding_routes::binding_generation_and_target_preserve_exact_inputs
    assert(first.is_none() ==> result == Ok(None));
    let digits: &[u8] = &[b'7'];
    let padded: &[u8] = &[b'0',b'7'];
    proof {
        vstd::assert_seqs_equal!(digits@ == seq![b'7']);
        reveal_with_fuel(cma_api_rest::creation_key::decimal_day_value, 3);
        assert(cma_api_rest::creation_key::decimal_day_value(digits@) == 7);
    }
    let exact = binding_generation_header(Some(digits), false);
    let noncanonical = binding_generation_header(Some(padded), false);
    assert(exact == Ok(Some(7)));
    assert(noncanonical == Err(()));
}

pub fn check_advertisement(version:u16,slug:&[u8],url:Option<(&str,usize,bool,bool)>) {
    let result = binding_advertisement(version,slug,url);
    assert(result ==> version == 1 && url.is_some() && url.unwrap().1 == 0 && !url.unwrap().2 && !url.unwrap().3); // checks binding_advertisement_rule with binding_route_client::check_advertisement in binding_routes::binding_advertisement_accepts_only_exact_schema_and_gateway
    proof { reveal_strlit("https"); }
    let allowed = binding_advertisement(1,&[b'a'],Some(("https",0,false,false)));
    let rejects = binding_advertisement(1,&[b'A'],Some(("https",0,false,false)));
    assert(allowed && !rejects);
}

pub fn check_gateway(expected:Option<&str>,advertised:&str,aliases:&[&str]) {
    let result = binding_gateway(expected,advertised,aliases);
    assert(expected.is_some() && expected.unwrap()@ == advertised@ ==> result); // checks binding_gateway_rule with binding_route_client::check_gateway in binding_routes::binding_advertisement_accepts_only_exact_schema_and_gateway
    assert(expected.is_none() ==> result);
    proof { reveal_strlit("gateway"); reveal_strlit("other"); }
    let exact = binding_gateway(Some("gateway"),"gateway",&[]);
    let denied = binding_gateway(Some("gateway"),"other",&[]);
    assert(exact && !denied);
}

pub fn check_conversation_id(value:&[u8]) {
    let result = binding_conversation_id(value);
    assert(result ==> 8 <= value.len() <= 128); // checks binding_conversation_id_rule with binding_route_client::check_conversation_id in binding_routes::binding_conversation_retirement_and_replay_preserve_scope
    assert(result ==> forall|i:int| 0 <= i < value.len() ==> (48 <= #[trigger] value@[i] <= 57 || 65 <= value@[i] <= 90 || 97 <= value@[i] <= 122 || value@[i] == 45 || value@[i] == 95));
    let valid = [b'a';8];
    proof { assert forall|i:int| 0 <= i < 8 implies #[trigger] valid@[i] == b'a' by {} }
    let accepted = binding_conversation_id(&valid);
    let refused = binding_conversation_id(&[b'a';7]);
    assert(accepted && !refused);
}

pub fn check_binding_attach(existing:bool,source_user:bool,readiness:BindingReadiness,current:u64,requested:Option<u64>,guarded:bool,id:&[u8]) {
    let result = binding_attach(existing,source_user,readiness,current,requested,guarded,id);
    assert(!existing && source_user && requested.is_some() && requested.unwrap() != current ==> result == BindingConversationAction::Conflict); // checks binding_attach_rule with binding_route_client::check_binding_attach in binding_routes::binding_conversation_retirement_and_replay_preserve_scope
    assert(existing || !source_user ==> result == BindingConversationAction::Domain);
    let valid = [b'a';8];
    proof { assert forall|i:int| 0 <= i < 8 implies #[trigger] valid@[i] == b'a' by {} }
    let accepted = binding_attach(false,true,BindingReadiness::Ready,3,Some(3),true,&valid);
    let stale = binding_attach(false,true,BindingReadiness::Unavailable,3,Some(2),true,&[]);
    assert(accepted == BindingConversationAction::Transport && stale == BindingConversationAction::Conflict);
}

pub fn check_binding_remove(existing:bool,source_user:bool,id:&[u8]) {
    let result = binding_remove(existing,source_user,id);
    assert(existing || !source_user ==> result == BindingRemovalAction::Domain); // checks binding_remove_rule with binding_route_client::check_binding_remove in binding_routes::binding_conversation_retirement_and_replay_preserve_scope
    let valid = [b'a';8];
    proof { assert forall|i:int| 0 <= i < 8 implies #[trigger] valid@[i] == b'a' by {} }
    let kept = binding_remove(false,true,&valid);
    let refused = binding_remove(false,true,&[b'a';7]);
    assert(kept == BindingRemovalAction::Transport && refused == BindingRemovalAction::InvalidIdentifier);
}

pub fn check_binding_replay(created:bool,stored:&[u8]) {
    let result = binding_replay(created,stored);
    assert(created ==> result.0 == 201); // checks binding_replay_rule with binding_route_client::check_binding_replay in binding_routes::binding_conversation_retirement_and_replay_preserve_scope
    assert(!created ==> result.0 == 200);
    let internal: &[u8] = &[b'i',b'n',b'c',b'_'];
    proof {
        vstd::assert_seqs_equal!(internal@.take(4) == seq![b'i',b'n',b'c',b'_']);
    }
    let fresh = binding_replay(true,internal);
    let replayed = binding_replay(false,&[b'a']);
    assert(fresh == (201,ConversationIdSource::Requested));
    assert(replayed == (200,ConversationIdSource::Stored));
}

pub fn check_binding_target(agent:Option<u8>,endpoint:Option<u16>) {
    let result = binding_target(agent,endpoint);
    assert(agent.is_some() ==> result == BindingTargetPlan::Existing(agent.unwrap())); // checks binding_target_rule with binding_route_client::check_binding_target in binding_routes::binding_generation_and_target_preserve_exact_inputs
    assert(agent.is_none() ==> result == BindingTargetPlan::Profile(endpoint));
    let retained = binding_target(Some(5u8),Some(11u16));
    let new = binding_target(None::<u8>,None::<u16>);
    assert(retained == BindingTargetPlan::Existing(5) && new == BindingTargetPlan::Profile(None));
}

pub fn check_binding_result(observed:Result<u8,u16>,status:u16) {
    let result = binding_result(observed,status);
    assert(observed is Ok ==> result == Ok((status,observed->Ok_0))); // checks binding_result_rule with binding_route_client::check_binding_result in binding_routes::binding_view_and_refusal_preserve_wire_contract
    assert(observed is Err ==> result == Err(observed->Err_0));
    let ok = binding_result(Ok::<u8,u16>(7),200);
    let err = binding_result(Err::<u8,u16>(8),200);
    assert(ok == Ok((200,7)) && err == Err(8));
}

pub fn check_binding_state(state:BindingStatus<u8>) {
    let result = binding_state(state);
    assert(match state { BindingStatus::Failed(reason) => result == ("failed",Some(reason)), _ => true }); // checks binding_state_rule with binding_route_client::check_binding_state in binding_routes::binding_view_and_refusal_preserve_wire_contract
    let ready = binding_state(BindingStatus::<u8>::Ready);
    let failed = binding_state(BindingStatus::Failed(23u8));
    assert(ready == ("ready",None) && failed == ("failed",Some(23)));
}

pub fn check_conversation_state(state:ConversationStatus) {
    let result = conversation_state(state);
    assert(state is Retiring ==> result == "retiring"); // checks conversation_state_rule with binding_route_client::check_conversation_state in binding_routes::binding_view_and_refusal_preserve_wire_contract
    let ready = conversation_state(ConversationStatus::Ready);
    let failed = conversation_state(ConversationStatus::Failed);
    assert(ready == "ready" && failed == "failed");
}

pub fn check_binding_failure(reason:BindingFailure) {
    let result = binding_failure(reason);
    assert(reason is Unavailable ==> result == BindingFailureReply::Problem(503,"binding_unavailable",true)); // checks binding_failure_rule with binding_route_client::check_binding_failure in binding_routes::binding_view_and_refusal_preserve_wire_contract
    let conflict = binding_failure(BindingFailure::Conflict);
    let pause = binding_failure(BindingFailure::AdmissionPaused);
    assert(conflict == BindingFailureReply::Problem(409,"binding_not_ready",false) && pause == BindingFailureReply::Pause);
}


pub fn check_binding_operation_header(count:usize,first:Option<&str>) {
    let result = binding_operation_header(count,first);
    assert(count != 1 ==> result == Err(())); // checks binding_operation_header_rule with binding_route_client::check_binding_operation_header in binding_routes::binding_reset_and_preparation_gates_preserve_exact_refusals
    assert(count == 1 && first.is_some() ==> result == Ok(first.unwrap()));
    assert(count == 1 && first.is_none() ==> result == Ok(""));
    let single = binding_operation_header(1,Some("operation"));
    let duplicate = binding_operation_header(2,Some("operation"));
    assert(single == Ok("operation") && duplicate == Err(()));
}

pub fn check_binding_owner(organization:bool,owner:u8) {
    let result = binding_owner(organization,owner);
    assert(organization ==> result == BindingOwner::Organization(owner)); // checks binding_owner_rule with binding_route_client::check_binding_owner in binding_routes::binding_reset_and_preparation_gates_preserve_exact_refusals
    assert(!organization ==> result == BindingOwner::Person(owner));
    let org = binding_owner(true,8u8);
    let person = binding_owner(false,8u8);
    assert(org == BindingOwner::Organization(8) && person == BindingOwner::Person(8));
}

pub fn check_reset_mode(receipt_only:bool) {
    let result = binding_reset_mode(receipt_only);
    assert(receipt_only ==> result == BindingResetMode::Receipt); // checks binding_reset_mode_rule with binding_route_client::check_reset_mode in binding_routes::binding_reset_and_preparation_gates_preserve_exact_refusals
    assert(!receipt_only ==> result == BindingResetMode::Reset);
    let read = binding_reset_mode(true);
    let change = binding_reset_mode(false);
    assert(read == BindingResetMode::Receipt && change == BindingResetMode::Reset);
}

pub fn check_reset_result(observed:Result<Option<u8>,u16>) {
    let result = binding_reset_result(observed);
    assert(observed is Ok && observed->Ok_0.is_some() ==> result == Ok((200,observed->Ok_0))); // checks binding_reset_result_rule with binding_route_client::check_reset_result in binding_routes::binding_reset_and_preparation_gates_preserve_exact_refusals
    assert(observed is Ok && observed->Ok_0.is_none() ==> result == Ok((204,None)));
    assert(observed is Err ==> result == Err(observed->Err_0));
    let found = binding_reset_result(Ok::<_,u16>(Some(7u8)));
    let absent = binding_reset_result(Ok::<Option<u8>,u16>(None));
    let refused = binding_reset_result(Err::<Option<u8>,u16>(8));
    assert(found == Ok((200,Some(7))) && absent == Ok((204,None)) && refused == Err(8));
}

pub fn check_preparation_version(version:u16) {
    let result = binding_preparation_version(version);
    assert(result <==> version == 1); // checks binding_preparation_version_rule with binding_route_client::check_preparation_version in binding_routes::binding_reset_and_preparation_gates_preserve_exact_refusals
    let accepted = binding_preparation_version(1);
    let refused = binding_preparation_version(2);
    assert(accepted && !refused);
}

pub fn check_preparation_admission(gateway:bool,provider:bool,enabled:bool) {
    let result = binding_preparation_admission(gateway,provider,enabled);
    assert(!gateway || !provider ==> result == PreparationAdmission::Forbidden); // checks binding_preparation_admission_rule with binding_route_client::check_preparation_admission in binding_routes::binding_reset_and_preparation_gates_preserve_exact_refusals
    assert(gateway && provider && !enabled ==> result == PreparationAdmission::Disabled);
    assert(gateway && provider && enabled ==> result == PreparationAdmission::Allowed);
    let accepted = binding_preparation_admission(true,true,true);
    let denied = binding_preparation_admission(true,false,false);
    assert(accepted == PreparationAdmission::Allowed && denied == PreparationAdmission::Forbidden);
}

pub fn check_preparation_key(version:u16,count:usize,operation:Option<&str>,header:Option<&str>) {
    let result = binding_preparation_key(version,count,operation,header);
    assert(result ==> version == 1 && count == 1); // checks binding_preparation_key_rule with binding_route_client::check_preparation_key in binding_routes::binding_reset_and_preparation_gates_preserve_exact_refusals
    assert(result <==> version == 1 && count == 1 && (operation.is_none() && header.is_none() || operation.is_some() && header.is_some() && operation.unwrap()@ == header.unwrap()@));
    proof { reveal_strlit("expected"); reveal_strlit("other"); }
    let accepted = binding_preparation_key(1,1,Some("expected"),Some("expected"));
    let mismatched = binding_preparation_key(1,1,Some("expected"),Some("other"));
    let duplicate = binding_preparation_key(1,2,Some("expected"),Some("expected"));
    assert(accepted && !mismatched && !duplicate);
}

pub fn check_inspection_advice(reason:Option<u8>) {
    let result = binding_inspection_advice(reason);
    assert(result.1 == reason); // checks binding_inspection_advice_rule with binding_route_client::check_inspection_advice in binding_routes::binding_reset_and_preparation_gates_preserve_exact_refusals
    assert(result.0 <==> reason.is_none());
    let eligible = binding_inspection_advice(None::<u8>);
    let refused = binding_inspection_advice(Some(9u8));
    assert(eligible == (true,None) && refused == (false,Some(9)));
}

pub fn check_preparation_fingerprint(receipt:u8,observed:Result<u16,u32>) {
    let result = binding_preparation_fingerprint(receipt,observed);
    assert(observed is Ok ==> result == Ok((receipt,observed->Ok_0))); // checks binding_preparation_fingerprint_rule with binding_route_client::check_preparation_fingerprint in binding_routes::binding_reset_and_preparation_gates_preserve_exact_refusals
    assert(observed is Err ==> result == Err(()));
    let accepted = binding_preparation_fingerprint(6u8,Ok::<u16,u32>(17));
    let refused = binding_preparation_fingerprint(6u8,Err::<u16,u32>(5));
    assert(accepted == Ok((6,17)) && refused == Err(()));
}

}
