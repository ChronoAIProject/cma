verus! {

#[verifier::prophetic]
pub open spec fn ready_comparison_bound<T, F: FnOnce(T, T) -> bool>(
    expected: Option<T>, observed: Option<T>, compare: F,
) -> bool {
    match (expected, observed) {
        (Some(expected), Some(observed)) => {
            let pair = (expected, observed);
            &&& compare.requires(pair)
            &&& forall |left: bool, right: bool|
                #[trigger] compare.ensures(pair, left) && #[trigger] compare.ensures(pair, right) ==> left == right
        },
        _ => expected is None || observed is None,
    }
}

#[verifier::prophetic]
pub open spec fn ready_record_equality_result<T, F: FnOnce(T, T) -> bool>(
    expected: Option<T>, observed: Option<T>, compare: F, result: bool,
) -> bool {
    match (expected, observed) {
        (Some(expected), Some(observed)) => compare.ensures((expected, observed), result),
        _ => result == (expected.is_none() && observed.is_none()),
    }
}

#[verifier::prophetic]
pub open spec fn startup_parents_match_result<R, H, RuntimeEq, HomeEq>(
    current: StartupParents<'_, R, H>, claimed: StartupParents<'_, R, H>, scope: StartupParentScope,
    same_runtime: RuntimeEq, same_home: HomeEq, result: bool,
) -> bool
    where RuntimeEq: FnOnce(R, R) -> bool, HomeEq: FnOnce(H, H) -> bool,
{
    let exact_checkout = (current.commit is None && claimed.commit is None)
        || (current.commit matches Some(current) && (claimed.commit matches Some(claimed) && current@ == claimed@));
    let same_parent = (current.sandbox@, current.sandbox_created_at@, current.generation_high_water,
        current.workspace@, current.workspace_name@, current.workspace_created_at@,
        current.sandbox_fence, current.workspace_fence)
        == (claimed.sandbox@, claimed.sandbox_created_at@, claimed.generation_high_water,
            claimed.workspace@, claimed.workspace_name@, claimed.workspace_created_at@,
            claimed.sandbox_fence, claimed.workspace_fence);
    let comparable = current.runtime is Some && claimed.runtime is Some
        && (current.home is Some <==> claimed.home is Some);
    if same_parent && comparable && (scope is Identity || exact_checkout) {
        exists |runtime: bool|
            #[trigger] same_runtime.ensures((current.runtime->Some_0, claimed.runtime->Some_0), runtime)
                && (if !runtime { !result } else {
                    match (current.home, claimed.home) {
                        (Some(home), Some(original)) => same_home.ensures((home, original), result),
                        _ => result,
                    }
                })
    } else {
        !result
    }
}

}
