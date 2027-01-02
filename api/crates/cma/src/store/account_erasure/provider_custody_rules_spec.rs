verus! {

pub open spec fn issuance_aggregate_rule(
    observed_owner: Option<&str>, observed_revision: Option<i64>, owner: &str, revision: i64, matches: bool,
) -> bool {
    matches <==> (observed_owner matches Some(value) && value@ == owner@)
        && observed_revision == Some(revision)
}

pub open spec fn issuance_fence_rule(observed: Option<Result<i64, ()>>, marked: Option<bool>) -> bool {
    match observed {
        None => marked == Some(false),
        Some(Ok(value)) => {
            if value < 0 { marked.is_none() } else { marked == Some(value > 0) }
        },
        Some(Err(())) => marked.is_none(),
    }
}

pub open spec fn retained_mint_rule<'a>(
    sandbox: &str, owner: &str, marked: bool, observation: MintObservation<'a>, retained: MintRetention<'a>,
) -> bool {
    match observation {
        MintObservation::Absent => if marked { retained is MissingProof } else { retained is None },
        MintObservation::Unreadable => retained is MissingProof,
        MintObservation::Read(mint) => {
            let exact = mint.sandbox@ == sandbox@ && mint.owner@ == owner@;
            if exact {
                retained matches MintRetention::Operation(operation) && operation@ == mint.operation@
            } else {
                retained is MissingProof
            }
        },
    }
}

}
