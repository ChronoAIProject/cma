verus! {

pub open spec fn rebuilt_step_rule(revision: u64, expected: u64, held: Option<bool>, step: RebuildStep) -> bool {
    step == if revision != expected {
        RebuildStep::Stale
    } else {
        match held {
            None => RebuildStep::Hold,
            Some(held) => if held { RebuildStep::Publish } else { RebuildStep::Stale },
        }
    }
}

pub open spec fn adoption_offer_rule<P>(
    staged: bool, unselected: bool, observed: Option<P>, offer: Option<Option<P>>,
) -> bool {
    offer == if staged {
        None::<Option<P>>
    } else if unselected {
        Some(None::<P>)
    } else {
        Some(observed)
    }
}

#[verifier::prophetic]
pub open spec fn added_entry_rule<'a, T, F: Fn(&'a T) -> bool>(next: &'a [T], kept: F, adds: bool) -> bool {
    if adds {
        exists |i: int| 0 <= i < next@.len() && !kept.ensures((&#[trigger] next@[i],), true)
    } else {
        forall |i: int| 0 <= i < next@.len() ==> kept.ensures((&#[trigger] next@[i],), true)
    }
}

pub open spec fn obligation_step_rule(adds: bool, held: Option<bool>, step: ObligationStep) -> bool {
    step == if !adds {
        ObligationStep::Publish
    } else {
        match held {
            None => ObligationStep::Hold,
            Some(held) => if held { ObligationStep::Publish } else { ObligationStep::Refuse },
        }
    }
}

// An unknown result is reported with one refusal. A known one is not reported through it.
#[verifier::prophetic]
pub open spec fn unavailable_answers_once<D, E, F: FnOnce(E) -> D>(unknown: bool, error: E, unavailable: F) -> bool {
    unknown ==> forall |one: D, other: D|
        #[trigger] unavailable.ensures((error,), one) && #[trigger] unavailable.ensures((error,), other) ==> one == other
}

#[verifier::prophetic]
pub open spec fn obligation_failure_rule<D, E, F: FnOnce(E) -> D>(
    unknown: bool, error: E, unavailable: F, failure: FenceFailure<D, E>,
) -> bool {
    if unknown {
        failure matches FenceFailure::Domain(refusal) && unavailable.ensures((error,), refusal)
    } else {
        failure == FenceFailure::<D, E>::Driver(error)
    }
}

pub open spec fn prior_log_rule<T>(
    agent: u64, recorded: Option<Option<T>>, proved: Option<ProvedLog<T>>, prior: PriorLog<T>,
) -> bool {
    prior == match (recorded, proved) {
        (Some(last), _) => PriorLog { entries: agent, last, head: last },
        (None, Some(proved)) => PriorLog {
            entries: proved.entries,
            last: proved.last,
            head: if proved.last is Some { proved.last } else { proved.scanned },
        },
        (None, None) => PriorLog { entries: agent, last: None, head: None },
    }
}

pub open spec fn publication_check_rule<P>(
    prepared: Option<P>, without_receipt: bool, check: PublicationCheck<P>,
) -> bool {
    check == match prepared {
        Some(prepared) => PublicationCheck::Prepared(prepared),
        None => if without_receipt { PublicationCheck::<P>::WithSandbox } else { PublicationCheck::<P>::Ordinary },
    }
}

} // verus!
