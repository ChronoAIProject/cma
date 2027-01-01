verus! {

pub open spec fn lifecycle_profile_refusal_rule<T>(
    failure: LifecycleProfileFailure<T>, result: LifecycleProfileRefusal<T>,
) -> bool {
    match result {
        LifecycleProfileRefusal::Forbidden => failure is Forbidden,
        LifecycleProfileRefusal::Conflict(actual) =>
            match failure { LifecycleProfileFailure::Conflict(input) => actual == input, _ => false },
        LifecycleProfileRefusal::Invalid(actual) => match failure {
            LifecycleProfileFailure::Invalid(input) => actual == input,
            LifecycleProfileFailure::Store(kind, input) => !(kind is Unavailable) && actual == input,
            _ => false,
        },
        LifecycleProfileRefusal::Unavailable => match failure {
            LifecycleProfileFailure::Store(kind, _) => kind is Unavailable,
            _ => false,
        },
    }
}

}
