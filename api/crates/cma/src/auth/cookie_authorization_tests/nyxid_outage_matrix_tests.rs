//! Auth-boundary outage contracts; no lifecycle or command service is constructed.
//! Run with `--nocapture` to retain the per-cell Markdown timing rows.
use super::*;
use axum::http::Method;

#[path = "nyxid_outage_matrix_harness.rs"]
mod harness;
use harness::{application, assert_boundary, expire_owner, run, setup, Boundary};

const READ: &str = "/api/v1/agents/outage-fixture";
const INPUT: &str = "/api/v1/agents/outage-fixture/input";
const CREATE: &str = "/api/v1/sandboxes";
const SERVICE: &str = "outage-matrix-service";
const ISSUER: &str = "https://identity.example.test";
const AUDIENCE: &str = "https://cma.example.test";
const KID: &str = "outage-matrix-key";
const RETRY_AFTER: Duration = Duration::from_secs(2);
const DELAY: Duration = Duration::from_millis(100);
const REQUEST_LIMIT: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    CookieFresh,
    CookieRefresh,
    DirectJwt,
    AgentKey,
    ProxyOwner,
    ProxyRefresh,
    ProxyNoOwner,
    ProxyExpiredKeys,
    ReadProof,
}

impl Entry {
    fn refreshes(self) -> bool {
        matches!(self, Self::CookieRefresh | Self::ProxyRefresh)
    }

    fn retains_cooldown(self) -> bool {
        matches!(self, Self::CookieFresh | Self::DirectJwt | Self::ProxyOwner)
    }

    fn is_proxy(self) -> bool {
        matches!(
            self,
            Self::ProxyOwner | Self::ProxyRefresh | Self::ProxyNoOwner | Self::ProxyExpiredKeys
        )
    }

    fn endpoint(self, fixture: &Fixture) -> &RwLock<Reply> {
        match self {
            Self::CookieRefresh | Self::ProxyRefresh => &fixture.control.exchange,
            Self::AgentKey | Self::ReadProof => &fixture.control.introspection,
            Self::ProxyNoOwner | Self::ProxyExpiredKeys => &fixture.control.jwks,
            _ => &fixture.control.userinfo,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    Http503,
    Hung,
    Delayed,
    Truncated,
    RateLimited,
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
            Self::Read => READ,
            Self::Input => INPUT,
            Self::Create => CREATE,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Outcome {
    status: StatusCode,
    code: Option<&'static str>,
    retryable: Option<bool>,
}

const OK: Outcome = Outcome {
    status: StatusCode::OK,
    code: None,
    retryable: None,
};
const STORE_FAILED: Outcome = Outcome {
    status: StatusCode::SERVICE_UNAVAILABLE,
    code: Some("store_failed"),
    retryable: Some(false),
};
const IDENTITY_UNAVAILABLE: Outcome = Outcome {
    status: StatusCode::SERVICE_UNAVAILABLE,
    code: Some("identity_unavailable"),
    retryable: Some(true),
};
const PROOF_UNAVAILABLE: Outcome = Outcome {
    status: StatusCode::SERVICE_UNAVAILABLE,
    code: Some("resource_request_unavailable"),
    retryable: None,
};
const PROOF_UNSUPPORTED: Outcome = Outcome {
    status: StatusCode::FORBIDDEN,
    code: Some("resource_request_unsupported"),
    retryable: None,
};

fn expected(entry: Entry, fault: Fault, kind: Kind) -> Outcome {
    if entry == Entry::ReadProof && kind != Kind::Read {
        return PROOF_UNSUPPORTED;
    }
    if fault == Fault::Delayed || entry == Entry::ProxyNoOwner {
        return OK;
    }
    if entry == Entry::ReadProof {
        return PROOF_UNAVAILABLE;
    }
    if entry.refreshes() || entry == Entry::ProxyExpiredKeys || fault == Fault::Truncated {
        return STORE_FAILED;
    }
    if fault == Fault::RateLimited || kind == Kind::Read {
        IDENTITY_UNAVAILABLE
    } else {
        STORE_FAILED
    }
}

macro_rules! requests {
    ($module:ident, $entry:ident, $fault:ident) => {
        mod $module {
            use super::*;
            #[tokio::test]
            async fn get_read() {
                run(Entry::$entry, Fault::$fault, Kind::Read, true).await;
            }
            #[tokio::test]
            async fn post_input_with_idempotency_key() {
                run(Entry::$entry, Fault::$fault, Kind::Input, true).await;
            }
            #[tokio::test]
            async fn post_create_auth_boundary() {
                run(Entry::$entry, Fault::$fault, Kind::Create, true).await;
            }
        }
    };
}

macro_rules! entry {
    ($module:ident, $entry:ident) => {
        mod $module {
            use super::*;
            requests!(http_503, $entry, Http503);
            requests!(hung, $entry, Hung);
            requests!(delayed, $entry, Delayed);
            requests!(truncated, $entry, Truncated);
            requests!(retry_after, $entry, RateLimited);
        }
    };
}

entry!(cookie_fresh, CookieFresh);
entry!(cookie_refresh, CookieRefresh);
entry!(direct_jwt, DirectJwt);
entry!(agent_key, AgentKey);
entry!(proxy_owner, ProxyOwner);
entry!(proxy_refresh, ProxyRefresh);
entry!(proxy_no_owner, ProxyNoOwner);
entry!(proxy_expired_keys, ProxyExpiredKeys);
entry!(read_proof, ReadProof);

#[tokio::test]
async fn create_refusal_evidence_disabled() {
    run(Entry::CookieFresh, Fault::Http503, Kind::Create, false).await;
}

#[tokio::test]
async fn composed_jwks_and_refresh_delays_have_separate_operation_budgets() {
    let (fixture, headers) = setup(Entry::ProxyRefresh, true).await;
    expire_owner(&fixture).await;
    let delay = Duration::from_millis(1600);
    fixture.control.jwks.write().await.delay = delay;
    fixture.control.exchange.write().await.delay = delay;
    let boundary = Arc::new(Boundary::default());
    let app = application(fixture.auth.clone(), boundary.clone());
    let response = assert_boundary(&app, &headers, &boundary, Kind::Read, OK, true).await;
    assert!(response.elapsed >= delay * 2);
    assert_eq!(fixture.control.exchange_requests.load(Ordering::SeqCst), 1);
}
