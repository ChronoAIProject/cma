use super::*;
use axum::http::{Method, Request};
use cma_am_auth::auth::nyxid_proxy::jwt::Signer;
use tower::ServiceExt;

mod assertions;
mod cases;
mod fixtures;
mod provider;

const RETRY_AFTER: Duration = Duration::from_secs(2);
const LONG_BACKOFF: Duration = Duration::from_secs(4);
const DELAY: Duration = Duration::from_millis(100);

// Keep HTTP and request deadlines on real time; advance only idle cache clocks.
async fn advance_idle(duration: Duration) {
    tokio::time::pause();
    tokio::time::advance(duration).await;
    tokio::time::resume();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    CookieFresh,
    DirectJwt,
    AgentKey,
    ProxyOwner,
    CookieRefresh,
    ProxyRefresh,
    ProxyExpiredKeys,
    ProxyNoOwner,
    ReadProof,
}

impl Entry {
    fn retains_cooldown(self) -> bool {
        matches!(self, Self::CookieFresh | Self::DirectJwt | Self::ProxyOwner)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    Http503,
    Hung,
    Truncated,
    RateLimited,
    LongBackoff,
    Delayed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Read,
    Input,
    Create,
}

impl Kind {
    fn path(self) -> &'static str {
        match self {
            Self::Read => "/api/v1/agents/fixture",
            Self::Input => "/api/v1/agents/fixture/input",
            Self::Create => "/api/v1/agents",
        }
    }
    fn method(self) -> Method {
        if self == Self::Read {
            Method::GET
        } else {
            Method::POST
        }
    }
}

#[test]
fn universe_has_exactly_the_required_partition() {
    let mut counts = [0; 4];
    let entries = [
        Entry::CookieFresh,
        Entry::DirectJwt,
        Entry::AgentKey,
        Entry::ProxyOwner,
        Entry::CookieRefresh,
        Entry::ProxyRefresh,
        Entry::ProxyExpiredKeys,
        Entry::ProxyNoOwner,
        Entry::ReadProof,
    ];
    for entry in entries {
        for fault in [
            Fault::Http503,
            Fault::Hung,
            Fault::Truncated,
            Fault::RateLimited,
            Fault::Delayed,
        ] {
            for kind in [Kind::Read, Kind::Input, Kind::Create] {
                counts[assertions::category(entry, fault, kind)] += 1;
            }
        }
    }
    counts[0] += 1; // The explicit evidence-disabled CookieFresh/Http503/Create duplicate.
    assert_eq!(counts, [85, 4, 10, 37]);
}

#[tokio::test]
async fn composed_jwks_and_refresh_delays_have_separate_operation_budgets() {
    let fixture = fixtures::Fixture::new(Entry::ProxyRefresh, true).await;
    advance_idle(Duration::from_secs(301)).await;
    let delay = Duration::from_millis(1600);
    *fixture.provider.jwks_delay.write().await = delay;
    *fixture.provider.token_delay.write().await = delay;
    let keys_before = fixture.provider.jwks_calls.load(Ordering::SeqCst);
    let started = std::time::Instant::now();
    let response = tokio::time::timeout(Duration::from_secs(4), fixture.request(Kind::Read))
        .await
        .expect("two independent provider operations must finish");
    assert_eq!(response.0, StatusCode::OK);
    assert!(started.elapsed() >= delay * 2);
    assert_eq!(
        fixture.provider.jwks_calls.load(Ordering::SeqCst),
        keys_before + 1
    );
    assert_eq!(fixture.provider.token_calls.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.entered.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.writes.load(Ordering::SeqCst), 0);
}
