verus! {

pub open spec fn key_http_policy_rule<T>(supplied: Option<T>, result: KeyHttpPolicy<T>) -> bool {
    result == KeyHttpPolicy::NoRedirects {
        connect_timeout_seconds: 1,
        total_timeout: match supplied {
            Some(timeout) => KeyTotalTimeout::Explicit(timeout),
            None => KeyTotalTimeout::DefaultSeconds(3),
        },
    }
}

}
