//! Prepare the retained Home and the two requests before invoking Revive.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("revive_home_requests_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReviveHomeRequests<Binding, Home, Request> {
    pub binding: Binding,
    pub home: Home,
    pub previous: Request,
    pub successor: Request,
}

// Rule — Admit the retained Home before rendering the original request, and derive the successor only from that exact request.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires revive_home_questions(&source, generation, verify_home, render, advance),
    ensures prepare_revive_home_requests_rule(&source, generation, verify_home, render, advance, &result),
))]
pub fn prepare_revive_home_requests<Binding: Copy, Home: Copy, Lease, Request, Error>(
    source: Result<(Binding, Home, Lease), Error>,
    generation: u64,
    verify_home: impl FnOnce((Home, Lease)) -> Result<(), Error>,
    render: impl FnOnce(Binding) -> Result<Request, Error>,
    advance: impl FnOnce((Request, u64)) -> (Request, Request),
) -> Result<ReviveHomeRequests<Binding, Home, Request>, Error> {
    let (binding, home, lease) = source?;
    verify_home((home, lease))?;
    let previous = render(binding)?;
    let (previous, successor) = advance((previous, generation));
    Ok(ReviveHomeRequests { binding, home, previous, successor })
}
