verus! {

#[verifier::prophetic]
pub open spec fn one_canonical_reaches_answer<F: FnOnce() -> Vec<String>>(canonical: F) -> bool {
    &&& canonical.requires(())
    &&& (exists|answer: Vec<String>| #[trigger] canonical.ensures((), answer))
    &&& (forall|left: Vec<String>, right: Vec<String>|
        #[trigger] canonical.ensures((), left) && #[trigger] canonical.ensures((), right)
            ==> left@ == right@)
}

#[verifier::prophetic]
pub open spec fn revive_successor_request_rule<Request, F: FnOnce() -> Vec<String>>(
    source: &Request,
    generation: u64,
    scope: Option<&[ServiceId]>,
    canonical: F,
    result: &RetainedSuccessor<Request>,
) -> bool {
    &&& result.request == *source
    &&& result.generation == generation
    &&& match scope {
        Some(services) => super::revive_caller_rules::scoped_reaches_result(services, result.reaches),
        None => exists |answer: Vec<String>| #[trigger] canonical.ensures((), answer)
            && result.reaches@ == answer@,
    }
}

}
