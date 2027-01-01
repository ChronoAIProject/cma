verus! {

pub open spec fn subscription_account_rule(previous: Option<usize>, allowed: bool) -> bool {
    allowed <==> previous is None || previous is Some && 1 <= previous->0 <= 256
}

pub open spec fn subscription_warm_rule(refresh: bool, previous: bool, allowed: bool) -> bool {
    allowed <==> !refresh && !previous
}


pub open spec fn subscription_deferred_login_rule(pinned: bool, legacy: bool, allowed: bool) -> bool {
    allowed <==> (pinned && legacy)
}


pub open spec fn subscription_login_credential_allowed_rule(value: Option<(usize, usize)>, allowed: bool) -> bool {
    allowed <==> (match value { Some((token, account)) => token != 0 && account != 0, None => false })
}


pub open spec fn subscription_login_reply_allowed_rule(error: bool, object: Option<bool>, allowed: bool) -> bool {
    allowed <==> (!error && object == Some(true))
}


pub open spec fn subscription_binding_owned_rule(binding: bool, source: Option<bool>, allowed: bool) -> bool {
    allowed <==> (binding && source == Some(true))
}


pub open spec fn subscription_request_allowed_rule(object: bool, call: Option<bool>, allowed: bool) -> bool {
    allowed <==> (object && call == Some(true))
}

pub open spec fn subscription_delivery_rule<T>(
    reply: Option<T>, result: Result<T, (i32, &'static str)>,
) -> bool {
    match reply {
        Some(frame) => result == Ok(frame),
        None => result == Err((-32001i32, "Re-login with Codex subscription to continue")),
    }
}


pub open spec fn subscription_legacy_lane_rule<L, A>(
    source: Result<L, A>, result: Result<L, &'static str>,
) -> bool {
    match source {
        Ok(legacy) => result == Ok(legacy),
        Err(_) => result == Err("admitted subscription binding requires an ownership policy"),
    }
}

pub open spec fn subscription_admitted_lane_rule<L, A>(
    source: Result<L, A>, result: Result<A, &'static str>,
) -> bool {
    match source {
        Err(admitted) => result == Ok(admitted),
        Ok(_) => result == Err("subscription binding ownership"),
    }
}

pub open spec fn subscription_custody_rule(
    stage: SubscriptionCustody, owned: bool, result: Option<&'static str>,
) -> bool {
    if owned {
        result is None
    } else {
        match stage {
            SubscriptionCustody::Source => result == Some("subscription source ownership"),
            SubscriptionCustody::Credential => result == Some("subscription result ownership"),
        }
    }
}

pub open spec fn subscription_inputs_rule<B, P>(
    binding: Option<B>, params: Option<P>, result: Option<(B, P)>,
) -> bool {
    match (binding, params) {
        (Some(binding), Some(params)) => result == Some((binding, params)),
        _ => result is None,
    }
}

pub open spec fn subscription_refresh_rule(flag: Option<bool>, refresh: bool) -> bool {
    refresh == (flag == Some(true))
}

}
