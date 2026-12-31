use std::cell::RefCell;

use cma_sandbox_ops::outbox_stored_identity::{verify_stored_identity, StoredDebtIdentityPort};
use cma_sandbox_ops::outbox_stored_identity_rules::{
    stored_debt_key_matches, stored_debt_shard_matches,
};
use cma_types::CompensationDebtKind;

struct IdentityRecorder {
    observed_id: &'static str,
    observed_key: Result<&'static str, &'static str>,
    shard: Result<i64, &'static str>,
    attempts: Result<i64, &'static str>,
    supplemental: Result<Option<&'static str>, &'static str>,
    native: Result<Option<&'static str>, &'static str>,
    calls: RefCell<Vec<&'static str>>,
}

impl Default for IdentityRecorder {
    fn default() -> Self {
        Self {
            observed_id: "historical-key",
            observed_key: Ok("historical-key"),
            shard: Ok(412),
            attempts: Ok(0),
            supplemental: Ok(None),
            native: Ok(None),
            calls: RefCell::default(),
        }
    }
}

impl StoredDebtIdentityPort for IdentityRecorder {
    type Error = &'static str;

    fn text(&self, field: &'static str) -> Result<&str, Self::Error> {
        self.calls.borrow_mut().push(field);
        match field {
            "sandbox_id" => Ok("fixture-sandbox"),
            "owner_id" => Ok("fixture-owner"),
            "_id" => Ok(self.observed_id),
            "debt_key" => self.observed_key,
            _ => panic!("unexpected text field {field}"),
        }
    }

    fn integer(&self, field: &'static str) -> Result<i64, Self::Error> {
        self.calls.borrow_mut().push(field);
        match field {
            "shard_id" => self.shard,
            "attempts" => self.attempts,
            "created_at_ms" | "next_attempt_at_ms" => Ok(0),
            _ => panic!("unexpected integer field {field}"),
        }
    }

    fn optional_integer(&self, field: &'static str) -> Result<Option<i64>, Self::Error> {
        self.calls.borrow_mut().push(field);
        assert!(matches!(
            field,
            "mint_dispatched_at_ms" | "pending_activated_at_ms"
        ));
        Ok(None)
    }

    fn kind(&self) -> Result<CompensationDebtKind, Self::Error> {
        self.calls.borrow_mut().push("kind");
        Ok(CompensationDebtKind::CredentialRevoke)
    }

    fn fence(&self) -> Result<u64, Self::Error> {
        self.calls.borrow_mut().push("fence");
        Ok(5)
    }

    fn supplemental_key(&self) -> Result<Option<String>, Self::Error> {
        self.calls.borrow_mut().push("supplemental");
        self.supplemental.map(|key| key.map(str::to_owned))
    }

    fn native_key(&self, kind: CompensationDebtKind) -> Result<Option<String>, Self::Error> {
        assert_eq!(kind, CompensationDebtKind::CredentialRevoke);
        self.calls.borrow_mut().push("native");
        self.native.map(|key| key.map(str::to_owned))
    }

    fn historical_key(&self, sandbox: &str, kind: CompensationDebtKind, fence: u64) -> String {
        assert_eq!(
            (sandbox, kind, fence),
            ("fixture-sandbox", CompensationDebtKind::CredentialRevoke, 5)
        );
        self.calls.borrow_mut().push("historical");
        "historical-key".into()
    }

    fn status(&self) -> Result<(), Self::Error> {
        self.calls.borrow_mut().push("status");
        Ok(())
    }

    fn invalid_envelope(&self) -> Self::Error {
        "envelope"
    }
}

#[test]
fn stored_identity_matches_full_keys_and_exact_shard() {
    assert!(stored_debt_key_matches("key-a", "key-a"));
    assert!(!stored_debt_key_matches("key-ab", "key-a"));
    assert!(!stored_debt_key_matches("key-a", "key-b"));
    assert!(stored_debt_shard_matches(412, 412));
    assert!(!stored_debt_shard_matches(411, 412));
    assert!(!stored_debt_shard_matches(413, 412));
}

#[test]
fn stored_identity_stops_at_the_first_refusal() {
    let prefix = [
        "sandbox_id",
        "owner_id",
        "kind",
        "fence",
        "supplemental",
        "native",
        "historical",
    ];
    let cases = [
        (
            IdentityRecorder {
                observed_id: "foreign",
                observed_key: Err("key read"),
                ..IdentityRecorder::default()
            },
            Err("envelope"),
            &["_id"][..],
        ),
        (
            IdentityRecorder {
                observed_key: Err("key read"),
                ..IdentityRecorder::default()
            },
            Err("key read"),
            &["_id", "debt_key"][..],
        ),
        (
            IdentityRecorder {
                observed_key: Ok("foreign"),
                shard: Err("shard read"),
                ..IdentityRecorder::default()
            },
            Err("envelope"),
            &["_id", "debt_key"][..],
        ),
        (
            IdentityRecorder {
                shard: Ok(411),
                attempts: Err("attempt read"),
                ..IdentityRecorder::default()
            },
            Err("envelope"),
            &["_id", "debt_key", "shard_id"][..],
        ),
        (
            IdentityRecorder {
                attempts: Ok(-1),
                ..IdentityRecorder::default()
            },
            Err("envelope"),
            &["_id", "debt_key", "shard_id", "attempts"][..],
        ),
        (
            IdentityRecorder::default(),
            Ok(()),
            &[
                "_id",
                "debt_key",
                "shard_id",
                "attempts",
                "created_at_ms",
                "mint_dispatched_at_ms",
                "pending_activated_at_ms",
                "next_attempt_at_ms",
                "status",
            ][..],
        ),
    ];
    for (port, result, reads) in cases {
        assert_eq!(verify_stored_identity(&port), result);
        assert_eq!(port.calls.into_inner(), [prefix.as_slice(), reads].concat());
    }
}

#[test]
fn stored_identity_preserves_supplemental_then_native_key_precedence() {
    let supplemental = IdentityRecorder {
        observed_id: "supplemental-key",
        observed_key: Ok("supplemental-key"),
        supplemental: Ok(Some("supplemental-key")),
        native: Err("native decode"),
        ..IdentityRecorder::default()
    };
    assert_eq!(verify_stored_identity(&supplemental), Ok(()));
    assert_eq!(
        &supplemental.calls.borrow()[4..7],
        ["supplemental", "_id", "debt_key"]
    );

    let native = IdentityRecorder {
        observed_id: "native-key",
        observed_key: Ok("native-key"),
        native: Ok(Some("native-key")),
        ..IdentityRecorder::default()
    };
    assert_eq!(verify_stored_identity(&native), Ok(()));
    assert_eq!(
        &native.calls.borrow()[4..8],
        ["supplemental", "native", "_id", "debt_key"]
    );

    let refused = IdentityRecorder {
        supplemental: Err("supplemental decode"),
        ..IdentityRecorder::default()
    };
    assert_eq!(verify_stored_identity(&refused), Err("supplemental decode"));
    assert_eq!(&refused.calls.borrow()[4..], ["supplemental"]);
}
