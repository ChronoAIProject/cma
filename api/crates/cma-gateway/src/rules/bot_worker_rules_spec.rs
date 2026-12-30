verus! {

pub open spec fn bot_renewal_rule(renewable: bool, now: u64, expiry: Option<u64>, due: bool) -> bool {
    due == (renewable && match expiry {
        Some(expiry) => expiry as int - now as int <= 259_200,
        None => false,
    })
}

pub open spec fn bot_recovery_rule(
    conflict: bool, pending_effect: bool, creating: bool, action: BotRecovery,
) -> bool {
    let may_recover = !conflict && !pending_effect;
    match action {
        BotRecovery::Preserve => !may_recover,
        BotRecovery::CleanupCreation { step, defer_seconds } => may_recover && creating
            && step@ == "cleanup_pending"@ && defer_seconds == 120,
        BotRecovery::Retry { step } => may_recover && !creating && step@ == "dependency_retry"@,
    }
}

pub open spec fn revoke_old_bot_key_rule(
    id: &str, agent: Option<&str>, route: Option<&str>, active: Option<&str>, revoke: bool,
) -> bool {
    let retained = set![
        super::audit::field_text(agent),
        super::audit::field_text(route),
        super::audit::field_text(active),
    ];
    revoke == !retained.contains(Some(id@))
}

pub open spec fn earlier_route_expiry_rule(agent: u64, route: u64, earlier: bool) -> bool {
    (earlier ==> route < agent) && (!earlier ==> agent <= route)
}

pub open spec fn replacement_generation_rule(current: u64, next: Option<u64>) -> bool {
    match next {
        Some(generation) => generation as int == current as int + 1,
        None => current == u64::MAX,
    }
}

pub open spec fn reconcile_bot_route_rule(delivery: bool, connection: bool, reconcile: bool) -> bool {
    reconcile == !(connection || !delivery)
}

pub open spec fn created_channel_rule(expected: &str, received: &str, same_keys: bool, accepted: bool) -> bool {
    accepted == (expected@ == received@ && same_keys)
}

pub open spec fn created_routes_rule(same_keys: bool, expected: Option<&str>, received: Seq<String>, accepted: bool) -> bool {
    accepted == (same_keys && match expected {
        Some(route) => received.len() == 1 && received[0]@ == route@,
        None => received.len() == 0,
    })
}


pub open spec fn cleanup_route_key_rule(
    discovered: Seq<String>, retained: Option<&str>, planned: Seq<String>,
) -> bool {
    match retained {
        Some(key) if !(exists |index: int| 0 <= index < discovered.len()
                && discovered[index]@ == key@) =>
            exists |appended: String| planned == discovered.push(appended) && appended@ == key@,
        _ => planned == discovered,
    }
}

}
