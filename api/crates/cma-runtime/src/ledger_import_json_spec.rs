verus! {

pub open spec fn json_node_quota_rule(remaining: Option<usize>) -> bool {
    remaining == Some(4096usize)
}

pub open spec fn json_node_charge_rule(remaining: Option<usize>, next: Option<usize>) -> bool {
    &&& (next.is_some() <==> remaining.is_some() && 0 < remaining.unwrap())
    &&& (next.is_some() ==> next.unwrap() as int + 1 == remaining.unwrap())
}

pub open spec fn json_admission_rule<E>(
    remaining: Option<usize>, decoded: Result<(), E>, result: JsonAdmission,
) -> bool {
    &&& (result == JsonAdmission::Capacity(4097) <==> remaining.is_none())
    &&& (result is Invalid <==> remaining.is_some() && decoded.is_err())
    &&& (result is CheckEnd <==> remaining.is_some() && decoded.is_ok())
}

}
