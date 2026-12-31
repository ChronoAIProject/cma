verus! {

pub open spec fn lifecycle_settlement_route_rule(
    token: Option<&str>, route: SettlementRoute,
) -> bool {
    &&& (route is Claimed) <==> (token is Some)
    &&& route matches SettlementRoute::Claimed(claim) ==> token == Some(claim)
    &&& route matches SettlementRoute::ReadPredecessor(fields) ==> {
        &&& fields@[0]@ == "status"@
        &&& fields@[1]@ == "op_lease"@
        &&& fields@[2]@ == "lease_token"@
        &&& fields@[3]@ == "lease_expires_at"@
    }
}

pub open spec fn lifecycle_predecessor_claim_rule(
    token: StoredLifecycleToken, holder: Option<&str>, fence: Option<i64>,
    expiry: StoredLifecycleExpiry, valid: bool,
) -> bool {
    valid <==> {
        ||| token is Absent && expiry is Absent
        ||| (token matches StoredLifecycleToken::Claim(Some((admitted, origin))) && {
            &&& expiry is Date
            &&& holder matches Some(retained) && retained@ == admitted@
            &&& fence == Some(origin)
        })
    }
}

}
