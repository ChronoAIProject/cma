verus! {

pub open spec fn recovery_claim_superseded_rule(disposition: ReportedDisposition, superseded: bool) -> bool {
    superseded == (disposition is CleanupOnly || disposition is TerminalPreserved)
}

pub open spec fn recovery_claim_lease_rule<C>(claim: Option<C>, lease: Lease<C>) -> bool {
    match lease {
        Lease::Granted(granted) => claim == Some(granted),
        Lease::Waiting => claim is None,
    }
}

} // verus!
