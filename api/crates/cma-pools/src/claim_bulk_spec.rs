verus! {

pub open spec fn pool_claim_bulk_receipt_rule(
    effect: PoolClaimBulkEffect,
    matched: i64,
    inserted: i64,
    deleted: i64,
    result: bool,
) -> bool {
    result <==> {
        ||| (effect matches PoolClaimBulkEffect::Admit { parent_write }
            && (matched == 1 && !parent_write || matched == 2 && parent_write)
            && inserted == 2)
        ||| effect is Adopt && matched == 3 && deleted == 1
    }
}

}
