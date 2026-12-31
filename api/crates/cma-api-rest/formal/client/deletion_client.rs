use cma_api_rest::deletion_rules::{
    acknowledges_deletion, command_parts, command_response,
    deletion_request_parts, document_token_allowed, CommandPartsError, DeletionRequestError,
};
use vstd::prelude::*;

verus! {

pub fn check_command_parts(key: Result<u8, u8>, body: Result<u16, u16>) {
    let result = command_parts(key, body);
    assert(key is Err ==> result == Err(CommandPartsError::Key(key->Err_0))); // checks command_parts_rule with deletion_client::check_command_parts in document_mutations_require_the_key_before_json
    assert(key is Ok && body is Err ==> result == Err(CommandPartsError::Body(body->Err_0)));
    assert(key is Ok && body is Ok ==> result == Ok((key->Ok_0, body->Ok_0)));
    let accepted = command_parts(Ok::<u8, u8>(5), Ok::<u16, u16>(300));
    let refused = command_parts(Err::<u8, u8>(7), Err::<u16, u16>(400));
    assert(accepted == Ok((5, 300)));
    assert(refused == Err(CommandPartsError::Key(7)));
}

pub fn check_deletion_request(other_auth: bool, key: Result<u8, u8>, body: Result<u16, u16>) {
    let result = deletion_request_parts(other_auth, key, body);
    assert((result == Err(DeletionRequestError::OwnerSessionRequired)) == other_auth); // checks deletion_request_rule with deletion_client::check_deletion_request in account_deletion_post_keeps_refusal_order_and_exact_acknowledgement
    assert(!other_auth && key is Err ==> result == Err(DeletionRequestError::Command(CommandPartsError::Key(key->Err_0))));
    assert(!other_auth && key is Ok && body is Err ==> result == Err(DeletionRequestError::Command(CommandPartsError::Body(body->Err_0))));
    assert(!other_auth && key is Ok && body is Ok ==> result == Ok((key->Ok_0, body->Ok_0)));
    let accepted = deletion_request_parts(false, Ok::<u8, u8>(9), Ok::<u16, u16>(500));
    let refused = deletion_request_parts(true, Err::<u8, u8>(7), Err::<u16, u16>(400));
    assert(accepted == Ok((9, 500)));
    assert(refused == Err(DeletionRequestError::OwnerSessionRequired));
}

pub fn check_deletion_acknowledgement(value: Option<&str>) {
    let result = acknowledges_deletion(value);
    assert(result <==> value.is_some() && value.unwrap()@ == "irreversible"@); // checks deletion_acknowledgement_rule with deletion_client::check_deletion_acknowledgement in account_deletion_post_keeps_refusal_order_and_exact_acknowledgement
    proof {
        reveal_strlit("irreversible");
        reveal_strlit("irreversible ");
    }
    let accepted = acknowledges_deletion(Some("irreversible"));
    let refused = acknowledges_deletion(Some("irreversible "));
    assert(accepted);
    assert(!refused);
}

pub fn check_command_response(value: Result<u64, u8>, status: u16) {
    let result = command_response(value, status);
    assert(value is Ok ==> result == Ok((status, value->Ok_0))); // checks command_response_rule with deletion_client::check_command_response in account_deletion_post_keeps_refusal_order_and_exact_acknowledgement
    assert(value is Err ==> result == Err(value->Err_0));
    let accepted = command_response(Ok::<u64, u8>(99), 202u16);
    let refused = command_response(Err::<u64, u8>(5), 202u16);
    assert(accepted == Ok((202u16, 99u64)));
    assert(refused == Err(5));
}

pub fn check_document_token(first: Option<&[u8]>, repeated: bool) {
    let result = document_token_allowed(first, repeated);
    assert(repeated ==> !result); // checks document_token_rule with deletion_client::check_document_token in document_mutations_require_the_key_before_json
    assert(first.is_none() && !repeated ==> result);
    assert(result && first.is_some() ==> first.unwrap()@.len() == 64);
    assert(result && first.is_some() ==> forall|i: int| 0 <= i < 64 ==> {
        let b = #[trigger] first.unwrap()@[i];
        b'0' <= b <= b'9' || b'a' <= b <= b'f'
    });
    let accepted = document_token_allowed(None, false);
    let short = document_token_allowed(Some(&[b'a', b'B']), false);
    let valid_field: &[u8] = &[b'a'; 64];
    let upper_field: &[u8] = &[b'A'; 64];
    let valid = document_token_allowed(Some(valid_field), false);
    let upper = document_token_allowed(Some(upper_field), false);
    let multiple = document_token_allowed(Some(valid_field), true);
    assert(accepted && valid);
    assert(!short);
    assert(upper_field@.len() == 64);
    assert(upper_field@[0] == b'A');
    assert(!upper);
    assert(!multiple);
}

}
