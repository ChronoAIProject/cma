verus! {

pub open spec fn owner_refusal_rule(
    status: u16, enabled: bool, json: bool, result: OwnerRefusal,
) -> bool {
    if json {
        result is KeepJson
    } else {
        &&& !(result is KeepJson)
        &&& result is SignIn <==> status == 401
        &&& result is Changed <==> status == 409
        &&& result is Disabled <==> status == 404 && !enabled
        &&& result is Account <==> status == 403 || status == 404 && enabled
        &&& result is Incomplete <==> status == 400 || status == 415 || status == 422
        &&& result is Retry <==> status != 400 && status != 401 && status != 403
            && status != 404 && status != 409 && status != 415 && status != 422
    }
}

}
