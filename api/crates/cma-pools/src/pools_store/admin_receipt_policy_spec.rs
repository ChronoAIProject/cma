verus! {

pub open spec fn pool_admin_receipt_expiry_rule(now_ms: i64, result: i64) -> bool {
    let expires = now_ms as int + 86_400_000;
    result as int == if expires <= i64::MAX as int { expires } else { i64::MAX as int }
}

pub open spec fn pool_admin_receipt_selection_rule<T, U>(
    kind: &AdminPoolWriteKind, target: T, disabled: Option<U>, result: Option<(T, Option<U>)>,
) -> bool {
    &&& (result is Some) <==> (*kind is Create)
    &&& (result matches Some((chosen, previous)) ==> chosen == target && previous == disabled)
}

}
