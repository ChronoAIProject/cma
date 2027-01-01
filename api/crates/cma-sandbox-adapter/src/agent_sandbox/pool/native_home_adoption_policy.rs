#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("native_home_adoption_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_home_precedence_rule(policy, home, binding_hold, result)))]
pub fn runtime_home_precedence<'a, E>(
    policy: Option<&'a E>,
    home: Option<&'a E>,
    binding_hold: bool,
) -> Option<&'a E> {
    if binding_hold && home.is_some() {
        home
    } else {
        policy
    }
}
