verus! {

pub open spec fn recovery_status_retry_rule<T>(phase: ResultPhase, ready_at: T, retry: Option<T>) -> bool {
    retry == if phase is Admitted { Some(ready_at) } else { None }
}

pub open spec fn recovery_status_observe_rule<T>(enabled: bool, request: Option<&T>, observe: bool) -> bool {
    observe == (enabled && request is None)
}

}
