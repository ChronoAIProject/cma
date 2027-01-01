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

}
