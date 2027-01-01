verus! {

pub open spec fn offline_checkout_identity_rule(
    saved: CheckoutIdentity<'_>, current: CheckoutIdentity<'_>, valid: bool,
) -> bool {
    let placement = (saved.worktree@, saved.workspace@, saved.sandbox@, saved.owner@);
    let observed = (current.worktree@, current.workspace@, current.sandbox@, current.owner@);
    let binding = match (saved.agent, current.agent) {
        (None, None) => true,
        (Some(left), Some(right)) => left@ == right@,
        _ => false,
    };
    valid == (placement == observed && (saved.name@, saved.path@) == (current.name@, current.path@) && binding)
}

}
