use cma_core_store::creation_settlement::rules::*;
use cma_core_store::stored_value::StoredValue;
use vstd::prelude::*;

verus! {

pub fn check_lifecycle_settlement_route(token: &str) {
    let claimed = lifecycle_settlement_route(StoredValue::Present(token));
    let predecessor = lifecycle_settlement_route(StoredValue::Absent);
    let malformed = lifecycle_settlement_route(StoredValue::Malformed);
    let ghost exact = malformed is Refuse && (claimed matches SettlementRoute::Claimed(original) && original@ == token@)
        && (predecessor matches SettlementRoute::ReadPredecessor(fields)
            && fields@[0]@ == "status"@ && fields@[1]@ == "op_lease"@
            && fields@[2]@ == "lease_token"@ && fields@[3]@ == "lease_expires_at"@);
    assert(exact); // checks lifecycle_settlement_route_rule with creation_settlement_client::check_lifecycle_settlement_route in creation_settlement::settlement_refuses_malformed_filter_and_predecessor_coordinates
}

pub fn check_lifecycle_predecessor_claim(holder: &str) {
    let exact = StoredLifecycleToken::Claim(Some((holder, 7)));
    let valid = lifecycle_predecessor_claim(exact, Some(holder), Some(7), StoredLifecycleExpiry::Date);
    let stale = lifecycle_predecessor_claim(exact, Some(holder), Some(8), StoredLifecycleExpiry::Date);
    let missing_expiry = lifecycle_predecessor_claim(exact, Some(holder), Some(7), StoredLifecycleExpiry::Absent);
    let unclaimed = lifecycle_predecessor_claim(StoredLifecycleToken::Absent, None, None, StoredLifecycleExpiry::Absent);
    let unexpected_date = lifecycle_predecessor_claim(StoredLifecycleToken::Absent, None, None, StoredLifecycleExpiry::Date);
    let ghost exact_result = valid && !stale && !missing_expiry && unclaimed && !unexpected_date;
    assert(exact_result); // checks lifecycle_predecessor_claim_rule with creation_settlement_client::check_lifecycle_predecessor_claim in creation_settlement::predecessor_requires_the_exact_claim_and_bson_expiry
}

}
