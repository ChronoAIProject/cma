verus! {

pub open spec fn command_parts_rule<K, B, KE, BE>(
    key: Result<K, KE>, body: Result<B, BE>, result: Result<(K, B), CommandPartsError<KE, BE>>,
) -> bool {
    &&& (result is Ok <==> key is Ok && body is Ok)
    &&& (result is Ok ==> result->Ok_0 == (key->Ok_0, body->Ok_0))
    &&& (key is Err ==> result == Err(CommandPartsError::Key(key->Err_0)))
    &&& (key is Ok && body is Err ==> result == Err(CommandPartsError::Body(body->Err_0)))
}

pub open spec fn deletion_request_rule<K, B, KE, BE>(
    other_auth: bool, key: Result<K, KE>, body: Result<B, BE>,
    result: Result<(K, B), DeletionRequestError<KE, BE>>,
) -> bool {
    &&& (result == Err(DeletionRequestError::OwnerSessionRequired) <==> other_auth)
    &&& (result is Ok <==> !other_auth && key is Ok && body is Ok)
    &&& (result is Ok ==> result->Ok_0 == (key->Ok_0, body->Ok_0))
    &&& (!other_auth && key is Err ==>
        result == Err(DeletionRequestError::Command(CommandPartsError::Key(key->Err_0))))
    &&& (!other_auth && key is Ok && body is Err ==>
        result == Err(DeletionRequestError::Command(CommandPartsError::Body(body->Err_0))))
}

pub open spec fn deletion_acknowledgement_rule(value: Option<&str>, result: bool) -> bool {
    result <==> value.is_some() && value.unwrap()@ == "irreversible"@
}

pub open spec fn command_response_rule<T, E>(
    value: Result<T, E>, status: u16, result: Result<(u16, T), E>,
) -> bool {
    &&& (result is Ok <==> value is Ok)
    &&& (value is Ok ==> result->Ok_0 == (status, value->Ok_0))
    &&& (value is Err ==> result == Err(value->Err_0))
}

pub open spec fn document_token_rule(first: Option<&[u8]>, repeated: bool, result: bool) -> bool {
    let valid = first.is_none() || (first.unwrap()@.len() == 64
        && forall|i: int| 0 <= i < 64 ==> {
            let b = #[trigger] first.unwrap()@[i];
            48 <= b <= 57 || 97 <= b <= 102
        });
    result <==> !repeated && valid
}

}
