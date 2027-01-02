verus! {

pub open spec fn detached_claim_result<T>(
    claim: &Option<T>, stored: bool, route: &Result<Option<T>, ()>,
) -> bool {
    match claim {
        Some(_) => *route == Ok(*claim),
        None if stored => *route == Err(()),
        None => *route == Ok(None),
    }
}

pub open spec fn detached_allocation_result<E>(
    observed: &Result<&str, E>, expected: &str, matches: bool,
) -> bool {
    matches <==> (observed matches Ok(allocation) && allocation@ == expected@)
}

pub open spec fn detached_published_candidate_result<'a, H, R>(
    home: &H, observed: &Option<(R, Option<&'a str>)>, claim: &str, candidate: &Option<(H, R)>,
) -> bool {
    match observed {
        Some((receipt, Some(name))) if name@ == claim@ => *candidate == Some((*home, *receipt)),
        _ => candidate.is_none(),
    }
}

pub open spec fn detached_published_fold_result<T, E>(
    previous: &Option<T>, candidate: &T, validation: &Result<(), E>,
    duplicate: &E, retained: &Result<T, E>,
) -> bool {
    match validation {
        Err(error) => *retained == Err(*error),
        Ok(()) if previous.is_some() => *retained == Err(*duplicate),
        Ok(()) => *retained == Ok(*candidate),
    }
}

pub open spec fn detached_publication_route_result<Published, Primary>(
    published: &Option<Published>, primary: &Option<Primary>,
    route: &DetachedPublication<Published, Primary>,
) -> bool {
    match published {
        Some(published) => *route == DetachedPublication::VerifyPublished(*published),
        None => match primary {
            Some(primary) => *route == DetachedPublication::CheckPrimary(*primary),
            None => *route == DetachedPublication::Publish,
        },
    }
}

#[verifier::prophetic]
pub open spec fn detached_published_replay_answers<R, C: FnOnce(R) -> bool>(
    request: bool, receipt: &Option<R>, same: C,
) -> bool {
    (request && (receipt is Some)) ==> crate::rules::answers_one_result_to(same, receipt->Some_0)
}

#[verifier::prophetic]
pub open spec fn detached_published_replay_result<R, C: FnOnce(R) -> bool>(
    request: bool, receipt: &Option<R>, same: C, replay: bool,
) -> bool {
    if request {
        match receipt {
            Some(receipt) => same.ensures((*receipt,), replay),
            None => !replay,
        }
    } else {
        !replay
    }
}

pub open spec fn detached_primary_compatible_result<R>(
    request: bool, receipt: &Option<R>, compatible: bool,
) -> bool {
    compatible <==> request && receipt.is_none()
}

}
