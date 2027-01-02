verus! {
    pub open spec fn sign_in_wake_rule(
        owner: &str, subject: &str, status: &str, services: &[&str], repository_wait: bool,
        retry_at: Option<i64>, now: i64, result: Option<i64>,
    ) -> bool {
        let waiting = status@ == "waiting_for_connection"@ && !repository_wait
            && services@.len() == 1 && services@[0]@ == "cma-credentials"@;
        match retry_at {
            None => result.is_none(),
            Some(old) => result.is_some() && result.unwrap() <= old
                && result == (if owner@ == subject@ && waiting && old > now { Some(now) } else { Some(old) }),
        }
    }

    pub open spec fn committed_sign_in_wake_rule<S, T>(
        committed: bool, sender: Option<S>, subject: T, result: Option<(S, T)>,
    ) -> bool {
        &&& (result is Some) == (committed && sender is Some)
        &&& (result is Some ==> sender is Some && result->Some_0 == (sender->Some_0, subject))
    }
}
