use std::sync::Mutex;

use cma_auth::SecretValue;
use cma_sandbox_ops::credential_material_rules::RetirementVersion;
use cma_sandbox_ops::outbox_credential_reauthorization::{
    qualify, QualificationFailure, Qualified, ReauthorizationPort, ReauthorizationReadError,
};
use layer2_core::sandbox::{RetirementAuthorityVersion, Sandbox};

use cma_sandbox_ops::outbox_credential_rules::*;

#[test]
fn credential_gate_rule() {
    assert_eq!(
        credential_gate(true, false, false),
        ReauthorizationGate::Hold
    );
    assert_eq!(
        credential_gate(false, true, true),
        ReauthorizationGate::Qualify
    );
    assert_eq!(
        credential_gate(false, true, false),
        ReauthorizationGate::Original
    );
}

#[test]
fn credential_grant_rule() {
    let original = RetirementVersion {
        grant: [1; 16],
        scope: [2; 32],
        granted_at_ms: 100,
        token_generation: Some(5),
    };
    assert_eq!(
        credential_grant(original, Some(original), original),
        GrantDisposition::Send
    );
    assert_eq!(
        credential_grant(original, None, original),
        GrantDisposition::CheckInitial
    );
    for changed in [
        RetirementVersion {
            grant: [7; 16],
            ..original
        },
        RetirementVersion {
            scope: [7; 32],
            ..original
        },
        RetirementVersion {
            granted_at_ms: 101,
            ..original
        },
        RetirementVersion {
            token_generation: None,
            ..original
        },
    ] {
        assert_eq!(
            credential_grant(original, Some(changed), original),
            GrantDisposition::CheckReplacement
        );
    }
    let foreign = RetirementVersion {
        scope: [7; 32],
        ..original
    };
    assert_eq!(
        credential_grant(original, Some(foreign), foreign),
        GrantDisposition::Hold
    );
}

struct ReauthorizationRecorder {
    expected_sandbox: Sandbox,
    sandbox: Result<Option<Sandbox>, ReauthorizationReadError>,
    token: Result<Option<SecretValue>, ReauthorizationReadError>,
    authority: Result<Option<RetirementAuthorityVersion>, ReauthorizationReadError>,
    observed_calls: Mutex<Vec<&'static str>>,
}

#[async_trait::async_trait]
impl ReauthorizationPort for ReauthorizationRecorder {
    async fn owner_sandbox(&self) -> Result<Option<Sandbox>, ReauthorizationReadError> {
        self.observed_calls.lock().unwrap().push("sandbox");
        self.sandbox.clone()
    }

    async fn retirement_token(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Option<SecretValue>, ReauthorizationReadError> {
        assert_eq!(sandbox.id, self.expected_sandbox.id);
        assert_eq!(sandbox.owner, self.expected_sandbox.owner);
        self.observed_calls.lock().unwrap().push("token");
        self.token.clone()
    }

    async fn retirement_authority(
        &self,
        sandbox: &Sandbox,
        token: &SecretValue,
    ) -> Result<Option<RetirementAuthorityVersion>, ReauthorizationReadError> {
        assert_eq!(sandbox.id, self.expected_sandbox.id);
        assert_eq!(sandbox.owner, self.expected_sandbox.owner);
        assert_eq!(token.expose(), "recorded-token");
        self.observed_calls.lock().unwrap().push("authority");
        self.authority
    }
}

#[tokio::test]
async fn reauthorization_reads_exact_custody_in_order() {
    let (sandbox, _) = super::runtime_authority_fixture();
    let original = RetirementAuthorityVersion {
        grant: [1; 16],
        scope: [2; 32],
        granted_at_ms: 100,
        token_generation: Some(5),
    };
    let observed = RetirementAuthorityVersion {
        token_generation: Some(6),
        ..original
    };
    let fixture = || ReauthorizationRecorder {
        expected_sandbox: sandbox.clone(),
        sandbox: Ok(Some(sandbox.clone())),
        token: Ok(Some(SecretValue::new("recorded-token".into()))),
        authority: Ok(Some(observed)),
        observed_calls: Mutex::new(Vec::new()),
    };

    let port = fixture();
    assert!(matches!(
        qualify(&port, None, None).await,
        Ok(Qualified::Original)
    ));
    assert!(port.observed_calls.lock().unwrap().is_empty());

    for admitted in [None, Some(original)] {
        let port = fixture();
        assert!(matches!(
            qualify(&port, Some(original), admitted).await,
            Ok(Qualified::Readmit(version)) if version == observed
        ));
        assert_eq!(
            *port.observed_calls.lock().unwrap(),
            ["sandbox", "token", "authority"]
        );
    }
    let port = fixture();
    assert!(matches!(
        qualify(&port, Some(original), Some(observed)).await,
        Ok(Qualified::Send(token)) if token.expose() == "recorded-token"
    ));
    assert_eq!(
        *port.observed_calls.lock().unwrap(),
        ["sandbox", "token", "authority"]
    );

    let mut port = fixture();
    port.sandbox = Ok(None);
    assert!(matches!(
        qualify(&port, Some(original), Some(observed)).await,
        Err(QualificationFailure::ReauthorizationRequired)
    ));
    assert_eq!(*port.observed_calls.lock().unwrap(), ["sandbox"]);

    let mut port = fixture();
    port.token = Ok(None);
    assert!(matches!(
        qualify(&port, Some(original), Some(observed)).await,
        Err(QualificationFailure::ReauthorizationRequired)
    ));
    assert_eq!(*port.observed_calls.lock().unwrap(), ["sandbox", "token"]);

    for admitted in [None, Some(observed)] {
        let mut port = fixture();
        port.authority = Ok(Some(original));
        assert!(matches!(
            qualify(&port, Some(original), admitted).await,
            Err(QualificationFailure::ReauthorizationRequired)
        ));
        assert_eq!(
            *port.observed_calls.lock().unwrap(),
            ["sandbox", "token", "authority"]
        );
    }

    let mut port = fixture();
    port.authority = Err(ReauthorizationReadError);
    assert!(matches!(
        qualify(&port, Some(original), Some(observed)).await,
        Err(QualificationFailure::Unavailable)
    ));
    assert_eq!(
        *port.observed_calls.lock().unwrap(),
        ["sandbox", "token", "authority"]
    );

    let mut port = fixture();
    port.authority = Ok(Some(RetirementAuthorityVersion {
        scope: [7; 32],
        ..observed
    }));
    assert!(matches!(
        qualify(&port, Some(original), Some(observed)).await,
        Err(QualificationFailure::ReauthorizationRequired)
    ));
    assert_eq!(
        *port.observed_calls.lock().unwrap(),
        ["sandbox", "token", "authority"]
    );
}

#[test]
fn credential_receipt_rule() {
    assert_eq!(
        credential_receipt(true, true, true, false, true, 1),
        ReceiptDisposition::Verified
    );
    assert_eq!(
        credential_receipt(true, true, true, true, false, 0),
        ReceiptDisposition::ProofUnavailable
    );
    assert_eq!(
        credential_receipt(true, false, true, true, false, 0),
        ReceiptDisposition::AuthorityMismatch
    );
}

#[test]
fn credential_quiesce_at_rule() {
    assert_eq!(credential_quiesce_at(100, 20), 120);
    assert_eq!(credential_quiesce_at(i64::MAX, 1), i64::MAX);
    assert_eq!(credential_quiesce_at(i64::MIN, -1), i64::MIN);
}

#[test]
fn credential_mint_listing_rule() {
    assert_eq!(
        credential_mint_listing(0, Some((None, 20)), Some(100)),
        MintListingDecision::Defer {
            due: 120,
            anchor: Some(100)
        }
    );
    assert_eq!(
        credential_mint_listing(0, Some((Some(100), 20)), Some(119)),
        MintListingDecision::Defer {
            due: 120,
            anchor: None
        }
    );
    assert_eq!(
        credential_mint_listing(0, Some((Some(100), 20)), Some(120)),
        MintListingDecision::Watch
    );
    assert_eq!(
        credential_mint_listing(1, Some((None, 20)), Some(100)),
        MintListingDecision::Settle
    );
}

#[test]
fn credential_merge_deferral_rule() {
    assert_eq!(
        credential_merge_deferral(Some((10, Some(1))), 20, Some(2)),
        (20, Some(1))
    );
    assert_eq!(
        credential_merge_deferral(Some((30, None)), 20, Some(2)),
        (30, Some(2))
    );
}

#[test]
fn credential_http_refusal_rule() {
    assert_eq!(
        credential_http_refusal(Some(401)),
        HttpRefusal::Reauthorization
    );
    for status in [None, Some(408), Some(429), Some(500), Some(599)] {
        assert_eq!(credential_http_refusal(status), HttpRefusal::Unavailable);
    }
    for status in [403, 404, 499, 600] {
        assert_eq!(
            credential_http_refusal(Some(status)),
            HttpRefusal::AuthorityMismatch
        );
    }
}

#[test]
fn credential_delete_replay_rule() {
    assert!(credential_delete_replay(404, false));
    assert!(credential_delete_replay(409, true));
    assert!(!credential_delete_replay(409, false));
    assert!(!credential_delete_replay(401, true));
}

#[test]
fn credential_watch_backoff_rule() {
    assert_eq!(
        [0, 1, 2, 3, 4, 5, u64::MAX].map(credential_watch_backoff),
        [15_000, 30_000, 60_000, 120_000, 300_000, 600_000, 600_000]
    );
}
