use cma_runtime_wire::runtime_failure::WireValueError;
use cma_sandbox_contract::home_snapshot_job::{
    HomeSnapshotExportJobReceipt, HomeSnapshotJobReceiptSource,
};

struct ExportJob(Result<String, WireValueError>);

impl HomeSnapshotJobReceiptSource for ExportJob {
    type Error = WireValueError;

    fn job_digest(&self) -> Result<String, Self::Error> {
        self.0.clone()
    }
}

#[test]
fn export_job_receipt_keeps_the_full_digest_and_exact_pod_identity() {
    let digest = "a".repeat(64);
    let original = ExportJob(Ok(digest.clone()));
    let receipt = HomeSnapshotExportJobReceipt {
        pod_reference: format!("cma-export-{}", &digest[..48]),
        request_sha256: digest,
        pod_generation: "é".repeat(126) + "a",
    };
    assert_eq!(receipt.validate_for(&original), Ok(()));
    let denied = WireValueError::Rejected("snapshot export job authority is inconsistent".into());

    let mut changed = receipt.clone();
    changed.request_sha256.replace_range(63..64, "b");
    assert_eq!(changed.validate_for(&original), Err(denied.clone()));
    changed = receipt.clone();
    changed.pod_reference.replace_range(58..59, "b");
    assert_eq!(changed.validate_for(&original), Err(denied.clone()));
    changed = receipt;
    changed.pod_generation.push('b');
    assert_eq!(changed.validate_for(&original), Err(denied));

    let error = WireValueError::Unavailable("original export job is unavailable".into());
    assert_eq!(
        changed.validate_for(&ExportJob(Err(error.clone()))),
        Err(error)
    );
}

#[test]
fn job_attempt_requires_exact_image_authority() {
    use cma_sandbox_contract::home_snapshot_job::checks::job_request_authorized;

    let digest = b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let image = Some((b"Registry/path_1:v2".as_slice(), digest.as_slice()));
    assert!(job_request_authorized(1, image));
    assert!(!job_request_authorized(0, image));
    assert!(!job_request_authorized(1, None));

    let long_repository = vec![b'a'; 513];
    assert!(job_request_authorized(3, Some((&long_repository[..512], digest))));
    assert!(!job_request_authorized(3, Some((&long_repository, digest))));
    assert!(!job_request_authorized(3, Some((b"registry path", digest))));
    assert!(!job_request_authorized(3, Some((b"registry", &digest[..63]))));

    let mut uppercase = *digest;
    uppercase[63] = b'F';
    assert!(!job_request_authorized(3, Some((b"registry", &uppercase))));
}
