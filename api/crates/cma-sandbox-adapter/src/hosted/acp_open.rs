//! Check attachment ownership before any admission or provider activity.

// formal: blocked — Compare the binding itself with the supplied quota owner. | IngressOwnershipPolicy owned by transport | A missing subscription is optional. A present subscription must be issued against this root before open. | foreign_root_is_refused
pub fn require_owner<S, P>(
    subscription: Option<&S>,
    policy: &P,
    belongs: impl FnOnce(&S, &P) -> bool,
) -> Result<(), &'static str> {
    if subscription.is_some_and(|binding| !belongs(binding, policy)) {
        return Err("subscription binding ownership");
    }
    Ok(())
}
