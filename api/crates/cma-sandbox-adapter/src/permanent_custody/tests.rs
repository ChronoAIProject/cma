use super::*;
use serde_json::json;
use std::{
    os::unix::fs::PermissionsExt,
    sync::{Arc, Mutex},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
const OP: &str = "de98646f-1234-4234-8234-0123456789ab";
struct Fixture {
    custody: GcsCustody,
    requests: Arc<Mutex<Vec<String>>>,
    task: tokio::task::JoinHandle<()>,
    path: std::path::PathBuf,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.task.abort();
        std::fs::remove_dir_all(&self.path).unwrap();
    }
}
async fn fixture(failure: &'static str) -> Fixture {
    let path = std::fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!("custody-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&path).unwrap();
    for (name, value) in [("create", "create-only"), ("verify", "read-only")] {
        std::fs::write(path.join(name), value).unwrap();
        std::fs::set_permissions(path.join(name), std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let observed = requests.clone();
    let task = tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut data = Vec::new();
            let mut buffer = [0; 4096];
            loop {
                let n = socket.read(&mut buffer).await.unwrap();
                if n == 0 {
                    break;
                }
                data.extend_from_slice(&buffer[..n]);
                if data.windows(4).any(|x| x == b"\r\n\r\n") {
                    break;
                }
            }
            let request = String::from_utf8_lossy(&data).to_string();
            observed.lock().unwrap().push(request.clone());
            let first = request.lines().next().unwrap();
            let writer = request.contains("Bearer create-only");
            if failure == "lost_reply" && first.starts_with("POST ") {
                drop(socket);
                continue;
            }
            let payload = if first.contains("testPermissions") {
                let mut p = vec![
                    "storage.buckets.get",
                    if writer {
                        "storage.objects.create"
                    } else {
                        "storage.objects.get"
                    },
                ];
                if failure == "destructive" {
                    p.push("storage.objects.delete");
                }
                if failure == "iam_malformed" {
                    b"{".to_vec()
                } else {
                    serde_json::to_vec(&json!({"permissions":p})).unwrap()
                }
            } else if first.starts_with("POST ") {
                b"{}".to_vec()
            } else if first.contains("alt=media") {
                if failure == "corrupt" {
                    b"broken".to_vec()
                } else {
                    b"archive".to_vec()
                }
            } else if first.contains("/o/") {
                let mut object = json!({
                    "bucket": if failure == "foreign_bucket" { "another-bucket" } else { "archive-fixture" },
                    "name": key(OP, if failure == "foreign_name" { b"another" } else { b"archive" }).unwrap(),
                    "generation": match failure {
                        "generation" => "2",
                        "zero_generation" => "0",
                        "malformed_generation" => "1x",
                        "generation_spelling" => "001",
                        _ => "1",
                    },
                    "size": if failure == "wrong_size" { "8" } else { "7" },
                    "eventBasedHold": failure != "hold",
                });
                match failure {
                    "deleted_field" => object["timeDeleted"] = serde_json::Value::Null,
                    "kms_field" => object["kmsKeyName"] = serde_json::Value::Null,
                    "customer_key" => object["customerEncryption"] = serde_json::Value::Null,
                    _ => {}
                }
                serde_json::to_vec(&object).unwrap()
            } else {
                let lifecycle = match failure {
                    "expiry" => json!([{"action":{"type":"Delete"}}]),
                    "invalid_lifecycle" => json!({}),
                    _ => json!([]),
                };
                let mut bucket = json!({
                    "name": if failure == "bucket_mismatch" { "another" } else { "archive-fixture" },
                    "labels": {"cma-retirement-operation": if failure == "bucket_operation" { "another" } else { OP }},
                    "metageneration": match failure {
                        "bucket_zero" => "0",
                        "bucket_spelling" => "001",
                        _ => "1",
                    },
                    "defaultEventBasedHold": failure != "bucket_hold",
                    "iamConfiguration": {
                        "uniformBucketLevelAccess": {"enabled": failure != "bucket_access"},
                        "publicAccessPrevention": if failure == "bucket_public" { "inherited" } else { "enforced" },
                    },
                    "lifecycle": {"rule": lifecycle},
                });
                if failure == "bucket_encryption" {
                    bucket["encryption"] = json!({"defaultKmsKeyName":null});
                }
                if failure == "bucket_absent_lifecycle" {
                    bucket.as_object_mut().unwrap().remove("lifecycle");
                }
                serde_json::to_vec(&bucket).unwrap()
            };
            let status = if first.contains("testPermissions") {
                match failure {
                    "iam_redirect" => "300 Multiple Choices",
                    "iam_denied" => "403 Forbidden",
                    "iam_last_success" => "299 Success",
                    _ => "200 OK",
                }
            } else if first.starts_with("POST ") {
                match failure {
                    "upload_success" => "200 OK",
                    "upload_last_success" => "299 Success",
                    "upload_redirect" => "300 Multiple Choices",
                    "upload_before_conflict" => "411 Length Required",
                    "upload_after_conflict" => "413 Content Too Large",
                    _ => "412 Precondition Failed",
                }
            } else {
                "200 OK"
            };
            let declared = if first.starts_with("POST ") {
                match failure {
                    "upload_truncated_body" => payload.len() + 1,
                    "upload_oversized_body" => 1024 * 1024 + 1,
                    _ => payload.len(),
                }
            } else {
                payload.len()
            };
            let header = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {declared}\r\nConnection: close\r\n\r\n",
            );
            socket.write_all(header.as_bytes()).await.unwrap();
            socket.write_all(&payload).await.unwrap();
        }
    });
    let mut custody = GcsCustody::new(
        "archive-fixture".into(),
        OP.into(),
        Some(path.join("create")),
        path.join("verify"),
    )
    .unwrap();
    custody.test_origin(url::Url::parse(&format!("http://{address}/")).unwrap());
    Fixture {
        custody,
        requests,
        task,
        path,
    }
}
#[tokio::test]
async fn lost_upload_reply_reconciles_exact_generation_with_independent_reader() {
    let fixture = fixture("lost_reply").await;
    let receipt = fixture
        .custody
        .retain(OP, b"archive".to_vec())
        .await
        .unwrap();
    assert_eq!(fixture.custody.read(&receipt).await.unwrap(), b"archive");
    let requests = fixture.requests.lock().unwrap();
    assert!(requests.iter().any(|r| r.starts_with("POST ")
        && r.contains("ifGenerationMatch=0")
        && r.contains("Bearer create-only")));
    assert!(requests
        .iter()
        .filter(|r| r.contains("alt=media"))
        .all(|r| r.contains("generation=1") && r.contains("Bearer read-only")));
    assert!(!requests
        .iter()
        .any(|r| r.starts_with("DELETE ") || r.starts_with("PUT ") || r.starts_with("PATCH ")));
}
#[tokio::test]
async fn destructive_credentials_expiry_missing_hold_and_corrupt_bytes_refuse() {
    for reason in ["destructive", "expiry", "hold", "corrupt"] {
        let fixture = fixture(reason).await;
        assert!(
            fixture
                .custody
                .retain(OP, b"archive".to_vec())
                .await
                .is_err(),
            "{reason}"
        );
    }
}
#[tokio::test]
async fn wrong_generation_hash_or_operation_cannot_be_read() {
    let fixture = fixture("generation").await;
    let mut receipt = ObjectReceipt {
        key: key(OP, b"archive").unwrap(),
        generation: "1".into(),
        sha256: digest(b"archive"),
        bytes: 7,
    };
    assert!(fixture.custody.read(&receipt).await.is_err());
    receipt.generation = "2".into();
    receipt.sha256 = digest(b"other");
    assert!(fixture.custody.read(&receipt).await.is_err());
    assert!(fixture
        .custody
        .retain(&uuid::Uuid::new_v4().to_string(), b"archive".to_vec())
        .await
        .is_err());
}

#[tokio::test]
async fn independent_readback_needs_no_creation_credential() {
    let fixture = fixture("").await;
    let mut read_only = GcsCustody::new(
        "archive-fixture".into(),
        OP.into(),
        None,
        fixture.path.join("verify"),
    )
    .unwrap();
    // Both clients use this fixture origin; no actual provider is contacted.
    let seen = fixture.custody.policy().await.unwrap();
    assert!(seen.independent_read_only);
    // Refusal is before any network request even with a readable token file.
    assert!(read_only.retain(OP, b"archive".to_vec()).await.is_err());
    // Exercise independent policy/reads on the same mock server address.
    let address = fixture
        .requests
        .lock()
        .unwrap()
        .first()
        .unwrap()
        .lines()
        .find(|l| l.to_ascii_lowercase().starts_with("host:"))
        .unwrap()
        .split_once(':')
        .unwrap()
        .1
        .trim()
        .to_string();
    read_only.test_origin(url::Url::parse(&format!("http://{address}/")).unwrap());
    assert_eq!(read_only.policy().await.unwrap(), seen);
    let receipt = ObjectReceipt {
        key: key(OP, b"archive").unwrap(),
        generation: "1".into(),
        sha256: digest(b"archive"),
        bytes: 7,
    };
    assert_eq!(read_only.read(&receipt).await.unwrap(), b"archive");
}

#[tokio::test]
async fn object_receipt_requires_live_cleartext_provider_identity() {
    for reason in [
        "foreign_bucket", "foreign_name", "hold", "deleted_field", "kms_field",
        "customer_key", "wrong_size", "zero_generation", "malformed_generation",
    ] {
        let fixture = fixture(reason).await;
        assert_eq!(fixture.custody.retain(OP, b"archive".to_vec()).await.unwrap_err(), REFUSED, "{reason}");
        assert!(!fixture.requests.lock().unwrap().iter().any(|line| line.contains("alt=media")), "{reason}");
    }

    let fixture = fixture("generation_spelling").await;
    let receipt = fixture.custody.retain(OP, b"archive".to_vec()).await.unwrap();
    assert_eq!(receipt.generation, "001");
    assert!(fixture.requests.lock().unwrap().iter().any(|line| {
        line.contains("alt=media") && line.contains("generation=001")
    }));
}

#[tokio::test]
async fn permission_exchange_requires_success_before_decoding_the_exact_pair() {
    for mode in ["iam_redirect", "iam_denied", "iam_malformed"] {
        let fixture = fixture(mode).await;
        assert_eq!(fixture.custody.retain(OP, b"archive".to_vec()).await.unwrap_err(), REFUSED, "{mode}");
        let requests = fixture.requests.lock().unwrap();
        assert!(requests.iter().any(|line| line.contains("testPermissions")), "{mode}");
        assert!(!requests.iter().any(|line| line.starts_with("POST ")), "{mode}");
    }
    for mode in ["", "iam_last_success"] {
        let fixture = fixture(mode).await;
        assert!(fixture.custody.policy().await.unwrap().independent_read_only, "{mode}");
    }
}

#[tokio::test]
async fn bucket_policy_refuses_before_iam_read_and_preserves_generation() {
    for mode in [
        "bucket_mismatch", "bucket_operation", "bucket_hold", "bucket_access", "bucket_public",
        "bucket_encryption", "expiry", "invalid_lifecycle", "bucket_zero",
    ] {
        let fixture = fixture(mode).await;
        assert_eq!(fixture.custody.policy().await.unwrap_err(), REFUSED, "{mode}");
        let requests = fixture.requests.lock().unwrap();
        assert_eq!(requests.len(), 1, "{mode}");
        assert!(!requests[0].contains("testPermissions"), "{mode}");
    }

    let absent = fixture("bucket_absent_lifecycle").await;
    assert!(absent.custody.policy().await.unwrap().permanent_hold);
    let leading_zero = fixture("bucket_spelling").await;
    assert_eq!(leading_zero.custody.policy().await.unwrap().metageneration, "001");
}

#[tokio::test]
async fn upload_precondition_response_reconciles_only_qualified_statuses() {
    for (response, reconcile) in [
        ("upload_success", true),
        ("upload_last_success", true),
        ("upload_redirect", false),
        ("upload_before_conflict", false),
        ("", true),
        ("upload_after_conflict", false),
    ] {
        let fixture = fixture(response).await;
        assert_eq!(fixture.custody.retain(OP, b"archive".to_vec()).await.is_ok(), reconcile);
        let requests = fixture.requests.lock().unwrap();
        let upload = requests.iter().find(|request| request.starts_with("POST ")).unwrap();
        assert!(upload.contains("ifGenerationMatch=0"));
        assert_eq!(requests.iter().any(|request| request.contains("alt=media")), reconcile);
    }

    let fixture = fixture("").await;
    assert!(fixture.custody.retain("foreign-operation", b"archive".to_vec()).await.is_err());
    assert!(fixture.requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn qualified_upload_body_failure_prevents_readback() {
    for failure in ["upload_truncated_body", "upload_oversized_body"] {
        let fixture = fixture(failure).await;
        assert!(fixture
            .custody
            .retain(OP, b"archive".to_vec())
            .await
            .is_err());
        let requests = fixture.requests.lock().unwrap();
        assert_eq!(
            requests
                .iter()
                .filter(|request| request.starts_with("POST "))
                .count(),
            1
        );
        assert!(!requests.iter().any(|request| request.contains("/o/")));
    }
}

#[tokio::test]
async fn custody_routes_only_the_original_object_namespace() {
    const DIGEST: &str = "0eb3e36bfb24dcd9bb1d1bece1531216b59539a8fde17ee80224af0653c92aa3";
    let fixture = fixture("").await;
    let key = format!("retirement-v1/{OP}/{DIGEST}");
    let foreign = "ab98646f-1234-4234-8234-0123456789ab";
    for malformed in [
        format!("retirement-v2/{OP}/{DIGEST}"),
        format!("retirement-v1/{foreign}/{DIGEST}"),
        format!("retirement-v1/{OP}/{}", DIGEST.to_uppercase()),
        format!("{key}/"),
    ] {
        let receipt = ObjectReceipt {
            key: malformed,
            generation: "1".into(),
            sha256: DIGEST.into(),
            bytes: 7,
        };
        assert_eq!(fixture.custody.read(&receipt).await.unwrap_err(), REFUSED);
    }
    assert!(fixture.requests.lock().unwrap().is_empty());

    let receipt = fixture.custody.retain(OP, b"archive".to_vec()).await.unwrap();
    assert_eq!(receipt.key, key);
    assert_eq!(receipt.generation, "1");
    let requests = fixture.requests.lock().unwrap();
    let upload = requests.iter().find(|request| request.starts_with("POST ")).unwrap();
    assert!(upload.contains("POST /upload/storage/v1/b/archive-fixture/o?"));
    assert!(upload.contains(&format!("name=retirement-v1%2F{OP}%2F{DIGEST}")));
    assert!(upload.contains("ifGenerationMatch=0"));
    assert!(upload.to_ascii_lowercase().contains("content-type: application/octet-stream"));
    assert!(requests.iter().any(|request| {
        request.starts_with("GET /storage/v1/b/archive-fixture/o/")
            && request.contains(&format!("retirement-v1%2F{OP}%2F{DIGEST}"))
            && request.contains("generation=1&alt=media")
    }));
}
