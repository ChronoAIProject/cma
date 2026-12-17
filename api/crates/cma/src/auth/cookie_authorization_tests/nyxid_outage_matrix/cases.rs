use super::*;
macro_rules! case {
    ($name:ident, $entry:ident, $fault:ident, $kind:ident, $evidence:expr) => {
        #[tokio::test]
        async fn $name() {
            assertions::run(Entry::$entry, Fault::$fault, Kind::$kind, $evidence).await;
        }
    };
}
mod cookie_fresh {
    use super::*;
    case!(http503_read, CookieFresh, Http503, Read, true);
    case!(http503_input, CookieFresh, Http503, Input, true);
    case!(http503_create, CookieFresh, Http503, Create, true);
    case!(hung_read, CookieFresh, Hung, Read, true);
    case!(hung_input, CookieFresh, Hung, Input, true);
    case!(hung_create, CookieFresh, Hung, Create, true);
    case!(truncated_read, CookieFresh, Truncated, Read, true);
    case!(truncated_input, CookieFresh, Truncated, Input, true);
    case!(truncated_create, CookieFresh, Truncated, Create, true);
    case!(ratelimited_read, CookieFresh, RateLimited, Read, true);
    case!(ratelimited_input, CookieFresh, RateLimited, Input, true);
    case!(ratelimited_create, CookieFresh, RateLimited, Create, true);
    case!(delayed_read, CookieFresh, Delayed, Read, true);
    case!(delayed_input, CookieFresh, Delayed, Input, true);
    case!(delayed_create, CookieFresh, Delayed, Create, true);
}
mod direct_jwt {
    use super::*;
    case!(http503_read, DirectJwt, Http503, Read, true);
    case!(http503_input, DirectJwt, Http503, Input, true);
    case!(http503_create, DirectJwt, Http503, Create, true);
    case!(hung_read, DirectJwt, Hung, Read, true);
    case!(hung_input, DirectJwt, Hung, Input, true);
    case!(hung_create, DirectJwt, Hung, Create, true);
    case!(truncated_read, DirectJwt, Truncated, Read, true);
    case!(truncated_input, DirectJwt, Truncated, Input, true);
    case!(truncated_create, DirectJwt, Truncated, Create, true);
    case!(ratelimited_read, DirectJwt, RateLimited, Read, true);
    case!(ratelimited_input, DirectJwt, RateLimited, Input, true);
    case!(ratelimited_create, DirectJwt, RateLimited, Create, true);
    case!(delayed_read, DirectJwt, Delayed, Read, true);
    case!(delayed_input, DirectJwt, Delayed, Input, true);
    case!(delayed_create, DirectJwt, Delayed, Create, true);
}
mod agent_key {
    use super::*;
    case!(http503_read, AgentKey, Http503, Read, true);
    case!(http503_input, AgentKey, Http503, Input, true);
    case!(http503_create, AgentKey, Http503, Create, true);
    case!(hung_read, AgentKey, Hung, Read, true);
    case!(hung_input, AgentKey, Hung, Input, true);
    case!(hung_create, AgentKey, Hung, Create, true);
    case!(truncated_read, AgentKey, Truncated, Read, true);
    case!(truncated_input, AgentKey, Truncated, Input, true);
    case!(truncated_create, AgentKey, Truncated, Create, true);
    case!(ratelimited_read, AgentKey, RateLimited, Read, true);
    case!(ratelimited_input, AgentKey, RateLimited, Input, true);
    case!(ratelimited_create, AgentKey, RateLimited, Create, true);
    case!(delayed_read, AgentKey, Delayed, Read, true);
    case!(delayed_input, AgentKey, Delayed, Input, true);
    case!(delayed_create, AgentKey, Delayed, Create, true);
}
mod proxy_owner {
    use super::*;
    case!(http503_read, ProxyOwner, Http503, Read, true);
    case!(http503_input, ProxyOwner, Http503, Input, true);
    case!(http503_create, ProxyOwner, Http503, Create, true);
    case!(hung_read, ProxyOwner, Hung, Read, true);
    case!(hung_input, ProxyOwner, Hung, Input, true);
    case!(hung_create, ProxyOwner, Hung, Create, true);
    case!(truncated_read, ProxyOwner, Truncated, Read, true);
    case!(truncated_input, ProxyOwner, Truncated, Input, true);
    case!(truncated_create, ProxyOwner, Truncated, Create, true);
    case!(ratelimited_read, ProxyOwner, RateLimited, Read, true);
    case!(ratelimited_input, ProxyOwner, RateLimited, Input, true);
    case!(ratelimited_create, ProxyOwner, RateLimited, Create, true);
    case!(delayed_read, ProxyOwner, Delayed, Read, true);
    case!(delayed_input, ProxyOwner, Delayed, Input, true);
    case!(delayed_create, ProxyOwner, Delayed, Create, true);
}
mod cookie_refresh {
    use super::*;
    case!(http503_read, CookieRefresh, Http503, Read, true);
    case!(http503_input, CookieRefresh, Http503, Input, true);
    case!(http503_create, CookieRefresh, Http503, Create, true);
    case!(hung_read, CookieRefresh, Hung, Read, true);
    case!(hung_input, CookieRefresh, Hung, Input, true);
    case!(hung_create, CookieRefresh, Hung, Create, true);
    case!(truncated_read, CookieRefresh, Truncated, Read, true);
    case!(truncated_input, CookieRefresh, Truncated, Input, true);
    case!(truncated_create, CookieRefresh, Truncated, Create, true);
    case!(ratelimited_read, CookieRefresh, RateLimited, Read, true);
    case!(ratelimited_input, CookieRefresh, RateLimited, Input, true);
    case!(ratelimited_create, CookieRefresh, RateLimited, Create, true);
    case!(delayed_read, CookieRefresh, Delayed, Read, true);
    case!(delayed_input, CookieRefresh, Delayed, Input, true);
    case!(delayed_create, CookieRefresh, Delayed, Create, true);
}
mod proxy_refresh {
    use super::*;
    case!(http503_read, ProxyRefresh, Http503, Read, true);
    case!(http503_input, ProxyRefresh, Http503, Input, true);
    case!(http503_create, ProxyRefresh, Http503, Create, true);
    case!(hung_read, ProxyRefresh, Hung, Read, true);
    case!(hung_input, ProxyRefresh, Hung, Input, true);
    case!(hung_create, ProxyRefresh, Hung, Create, true);
    case!(truncated_read, ProxyRefresh, Truncated, Read, true);
    case!(truncated_input, ProxyRefresh, Truncated, Input, true);
    case!(truncated_create, ProxyRefresh, Truncated, Create, true);
    case!(ratelimited_read, ProxyRefresh, RateLimited, Read, true);
    case!(ratelimited_input, ProxyRefresh, RateLimited, Input, true);
    case!(ratelimited_create, ProxyRefresh, RateLimited, Create, true);
    case!(delayed_read, ProxyRefresh, Delayed, Read, true);
    case!(delayed_input, ProxyRefresh, Delayed, Input, true);
    case!(delayed_create, ProxyRefresh, Delayed, Create, true);
}
mod proxy_expired_keys {
    use super::*;
    case!(http503_read, ProxyExpiredKeys, Http503, Read, true);
    case!(http503_input, ProxyExpiredKeys, Http503, Input, true);
    case!(http503_create, ProxyExpiredKeys, Http503, Create, true);
    case!(hung_read, ProxyExpiredKeys, Hung, Read, true);
    case!(hung_input, ProxyExpiredKeys, Hung, Input, true);
    case!(hung_create, ProxyExpiredKeys, Hung, Create, true);
    case!(truncated_read, ProxyExpiredKeys, Truncated, Read, true);
    case!(truncated_input, ProxyExpiredKeys, Truncated, Input, true);
    case!(truncated_create, ProxyExpiredKeys, Truncated, Create, true);
    case!(ratelimited_read, ProxyExpiredKeys, RateLimited, Read, true);
    case!(
        ratelimited_input,
        ProxyExpiredKeys,
        RateLimited,
        Input,
        true
    );
    case!(
        ratelimited_create,
        ProxyExpiredKeys,
        RateLimited,
        Create,
        true
    );
    case!(delayed_read, ProxyExpiredKeys, Delayed, Read, true);
    case!(delayed_input, ProxyExpiredKeys, Delayed, Input, true);
    case!(delayed_create, ProxyExpiredKeys, Delayed, Create, true);
}
mod proxy_no_owner {
    use super::*;
    case!(http503_read, ProxyNoOwner, Http503, Read, true);
    case!(http503_input, ProxyNoOwner, Http503, Input, true);
    case!(http503_create, ProxyNoOwner, Http503, Create, true);
    case!(hung_read, ProxyNoOwner, Hung, Read, true);
    case!(hung_input, ProxyNoOwner, Hung, Input, true);
    case!(hung_create, ProxyNoOwner, Hung, Create, true);
    case!(truncated_read, ProxyNoOwner, Truncated, Read, true);
    case!(truncated_input, ProxyNoOwner, Truncated, Input, true);
    case!(truncated_create, ProxyNoOwner, Truncated, Create, true);
    case!(ratelimited_read, ProxyNoOwner, RateLimited, Read, true);
    case!(ratelimited_input, ProxyNoOwner, RateLimited, Input, true);
    case!(ratelimited_create, ProxyNoOwner, RateLimited, Create, true);
    case!(delayed_read, ProxyNoOwner, Delayed, Read, true);
    case!(delayed_input, ProxyNoOwner, Delayed, Input, true);
    case!(delayed_create, ProxyNoOwner, Delayed, Create, true);
}
mod read_proof {
    use super::*;
    case!(http503_read, ReadProof, Http503, Read, true);
    case!(http503_input, ReadProof, Http503, Input, true);
    case!(http503_create, ReadProof, Http503, Create, true);
    case!(hung_read, ReadProof, Hung, Read, true);
    case!(hung_input, ReadProof, Hung, Input, true);
    case!(hung_create, ReadProof, Hung, Create, true);
    case!(truncated_read, ReadProof, Truncated, Read, true);
    case!(truncated_input, ReadProof, Truncated, Input, true);
    case!(truncated_create, ReadProof, Truncated, Create, true);
    case!(ratelimited_read, ReadProof, RateLimited, Read, true);
    case!(ratelimited_input, ReadProof, RateLimited, Input, true);
    case!(ratelimited_create, ReadProof, RateLimited, Create, true);
    case!(delayed_read, ReadProof, Delayed, Read, true);
    case!(delayed_input, ReadProof, Delayed, Input, true);
    case!(delayed_create, ReadProof, Delayed, Create, true);
}
case!(
    evidence_disabled_duplicate,
    CookieFresh,
    Http503,
    Create,
    false
);
