use cma_sandbox_adapter::hosted_subscription_policy::*;
use vstd::prelude::*;

verus! {

pub fn account(previous: Option<usize>) {
    let actual = subscription_account_allowed(previous);
    let absent = subscription_account_allowed(None);
    let max = subscription_account_allowed(Some(256));
    let empty = subscription_account_allowed(Some(0));
    let excess = subscription_account_allowed(Some(257));
    assert(actual == (match previous { Some(n) => 1 <= n <= 256, None => true }) && absent && max && !empty && !excess); // checks subscription_account_rule with subscription_policy::account in subscription_policy::exact_account_and_warm_boundaries
}

pub fn warm(refresh: bool, previous: bool) {
    let actual = subscription_warm_allowed(refresh, previous);
    let warm = subscription_warm_allowed(false,false);
    let refreshed = subscription_warm_allowed(true,false);
    let retained = subscription_warm_allowed(false,true);
    assert(actual == (!refresh && !previous) && warm && !refreshed && !retained); // checks subscription_warm_rule with subscription_policy::warm in subscription_policy::exact_account_and_warm_boundaries
}


pub fn check_subscription_deferred_login(pinned: bool, legacy: bool) {
    let actual = subscription_deferred_login(pinned, legacy);
    let yes = subscription_deferred_login(true,true); let no = subscription_deferred_login(true,false); let unpinned = subscription_deferred_login(false,true);
    assert(actual == (pinned && legacy) && yes && !no && !unpinned); // checks subscription_deferred_login_rule with subscription_policy::check_subscription_deferred_login in subscription_policy::subscription_deferred_login_boundaries
}


pub fn check_subscription_login_credential_allowed(value: Option<(usize, usize)>) {
    let actual = subscription_login_credential_allowed(value);
    let yes = subscription_login_credential_allowed(Some((1,1))); let none = subscription_login_credential_allowed(None); let no = subscription_login_credential_allowed(Some((1,0))); let empty = subscription_login_credential_allowed(Some((0,1)));
    assert(actual == (match value { Some((token, account)) => token != 0 && account != 0, None => false }) && yes && !none && !no && !empty); // checks subscription_login_credential_allowed_rule with subscription_policy::check_subscription_login_credential_allowed in subscription_policy::subscription_login_credential_allowed_boundaries
}


pub fn check_subscription_login_reply_allowed(error: bool, object: Option<bool>) {
    let actual = subscription_login_reply_allowed(error, object);
    let yes = subscription_login_reply_allowed(false,Some(true)); let no = subscription_login_reply_allowed(true,Some(true)); let absent = subscription_login_reply_allowed(false,None);
    assert(actual == (!error && object == Some(true)) && yes && !no && !absent); // checks subscription_login_reply_allowed_rule with subscription_policy::check_subscription_login_reply_allowed in subscription_policy::subscription_login_reply_allowed_boundaries
}


pub fn check_subscription_binding_owned(binding: bool, source: Option<bool>) {
    let actual = subscription_binding_owned(binding, source);
    let yes = subscription_binding_owned(true,Some(true)); let no = subscription_binding_owned(true,Some(false)); let foreign = subscription_binding_owned(false,Some(true));
    assert(actual == (binding && source == Some(true)) && yes && !no && !foreign); // checks subscription_binding_owned_rule with subscription_policy::check_subscription_binding_owned in subscription_policy::subscription_binding_owned_boundaries
}


pub fn check_subscription_request_allowed(object: bool, call: Option<bool>) {
    let actual = subscription_request_allowed(object, call);
    let yes = subscription_request_allowed(true,Some(true)); let no = subscription_request_allowed(true,Some(false)); let malformed = subscription_request_allowed(false,Some(true));
    assert(actual == (object && call == Some(true)) && yes && !no && !malformed); // checks subscription_request_allowed_rule with subscription_policy::check_subscription_request_allowed in subscription_policy::subscription_request_allowed_boundaries
}

}
