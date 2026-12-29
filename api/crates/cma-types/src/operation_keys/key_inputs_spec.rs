use vstd::prelude::proof;

verus! {
pub open spec fn effect_fields<'a>(
    resource: &'a str,
    operation: &'a str,
    fence: &'a str,
    kind: Effect<'a>,
    fields: [&'a str; 5],
) -> bool {
    &&& fields[0]@ == resource@
    &&& fields[1]@ == operation@
    &&& fields[2]@ == fence@
    &&& (kind is Credential) == (fields[3]@ == "credential"@)
    &&& (kind is PoolClaim) == (fields[3]@ == "warm_pool"@)
    &&& (kind is Supervisor) == (fields[3]@ == "supervisor"@)
    &&& match kind {
        Effect::Credential => fields[4]@ == "mint"@,
        Effect::Supervisor(action) => fields[4]@ == action@,
        Effect::PoolClaim => fields[4]@ == "claim_lease"@,
    }
}

pub open spec fn funding_fields<'a>(
    resource: &'a str,
    operation: &'a str,
    fence: &'a str,
    generation: &'a str,
    fields: [&'a str; 6],
) -> bool {
    &&& fields[0]@ == resource@
    &&& fields[1]@ == operation@
    &&& fields[2]@ == fence@
    &&& fields[3]@ == "funding"@
    &&& fields[4]@ == "operation"@
    &&& fields[5]@ == generation@
}

pub open spec fn reservation_fields<'a>(
    parent: &'a str,
    slot: &'a str,
    fields: [&'a str; 4],
) -> bool {
    &&& fields[0]@ == "funding"@
    &&& fields[1]@ == "reservation"@
    &&& fields[2]@ == parent@
    &&& fields[3]@ == slot@
}

pub open spec fn provider_fields<'a>(
    resource: &'a str,
    operation: &'a str,
    fence: &'a str,
    action: &'a str,
    target: &'a str,
    dispatch: &'a str,
    fields: [&'a str; 7],
) -> bool {
    &&& fields[0]@ == resource@
    &&& fields[1]@ == operation@
    &&& fields[2]@ == fence@
    &&& fields[3]@ == "provider"@
    &&& fields[4]@ == action@
    &&& fields[5]@ == target@
    &&& fields[6]@ == dispatch@
}

pub open spec fn compensation_fields<'a>(
    resource: &'a str,
    operation: &'a str,
    fence: &'a str,
    debt: &'a str,
    action: &'a str,
    target: &'a str,
    fields: [&'a str; 7],
) -> bool {
    &&& fields[0]@ == resource@
    &&& fields[1]@ == operation@
    &&& fields[2]@ == fence@
    &&& fields[3]@ == "compensation"@
    &&& fields[4]@ == debt@
    &&& fields[5]@ == action@
    &&& fields[6]@ == target@
}

pub open spec fn debt_fields(resource: &str, label: &str, fence: &str, input: Seq<char>) -> bool {
    input =~= "cma:v2:debt:"@ + resource@ + ":"@ + label@ + ":"@ + fence@
}
}
