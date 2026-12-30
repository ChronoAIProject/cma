verus! {

pub open spec fn effect_outcome_rule(reply: &EffectReply, result: Option<&str>) -> bool {
    let definitive = match reply {
        EffectReply::DriverError { server_refusal, unknown_commit, retryable_write } =>
            *server_refusal && !(*unknown_commit || *retryable_write),
        _ => false,
    };
    &&& (result == Some("acknowledged") <==> reply is Succeeded)
    &&& (result == Some("server_refused") <==> definitive)
    &&& (result.is_none() <==> !(reply is Succeeded || definitive))
}

}
