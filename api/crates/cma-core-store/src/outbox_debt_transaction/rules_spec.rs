verus! {

pub open spec fn first_activation_rule(status: OutboxStatus, now_ms: i64, activated: Option<i64>) -> bool {
    match activated {
        Some(at) => status == OutboxStatus::Pending && at == now_ms,
        None => status != OutboxStatus::Pending,
    }
}

}
