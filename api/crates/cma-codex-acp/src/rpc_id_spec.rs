verus! {

pub open spec fn rpc_id_text_rule(id: &RpcId, result: Option<&str>) -> bool {
    match id {
        RpcId::Int(_) => result is None,
        RpcId::Str(stored) => match result {
            Some(actual) => actual@ == stored@,
            None => false,
        },
    }
}

}
