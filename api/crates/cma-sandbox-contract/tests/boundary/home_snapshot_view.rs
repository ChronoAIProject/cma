use cma_runtime_wire::runtime_failure::WireValueError;
use cma_sandbox_contract::home_snapshot_view::{
    HomeSnapshotViewObservation, HomeSnapshotViewReceipt, HomeSnapshotViewSource,
};

struct Export {
    digest: Result<String, WireValueError>,
    source: String,
}

impl HomeSnapshotViewSource for Export {
    type Error = WireValueError;

    fn export_digest(&self) -> Result<String, Self::Error> {
        self.digest.clone()
    }

    fn source_storage_reference(&self) -> &str {
        &self.source
    }
}

#[test]
fn snapshot_view_checks_the_original_digest_name_and_generation() {
    let digest = "a".repeat(64);
    let volume = format!("cma-view-{}", &digest[..52]);
    let mut source = Export {
        digest: Ok(digest.clone()),
        source: "original-volume".into(),
    };
    let valid = HomeSnapshotViewReceipt {
        request_sha256: digest,
        volume_reference: volume.clone(),
        volume_generation: "é".repeat(126) + "a",
    };
    assert_eq!(valid.validate_for(&source), Ok(()));
    let denied =
        WireValueError::Rejected("snapshot export view does not match its source authority".into());

    let mut wrong = valid.clone();
    wrong.request_sha256.replace_range(63..64, "b");
    assert_eq!(wrong.validate_for(&source), Err(denied.clone()));
    wrong = valid.clone();
    wrong.volume_reference.replace_range(60..61, "b");
    assert_eq!(wrong.validate_for(&source), Err(denied.clone()));
    wrong = valid.clone();
    wrong.volume_generation.push('b');
    assert_eq!(wrong.validate_for(&source), Err(denied.clone()));
    source.source = volume;
    assert_eq!(valid.validate_for(&source), Err(denied));

    let unavailable = WireValueError::Unavailable("snapshot request is unavailable".into());
    source.digest = Err(unavailable.clone());
    assert_eq!(wrong.validate_for(&source), Err(unavailable));

    let observation = HomeSnapshotViewObservation {
        receipt: valid,
        bound_volume: None,
    };
    let encoded = serde_json::to_string(&observation).unwrap();
    assert!(encoded.starts_with(r#"{"receipt":{"request_sha256":"#));
    assert!(encoded.ends_with(r#""},"bound_volume":null}"#));
    assert_eq!(
        serde_json::from_str::<HomeSnapshotViewObservation>(&encoded).unwrap(),
        observation
    );
}
