//! Generation-specific storage acknowledgments for document reclamation.
use super::{unavailable, StorageMaintenance};
use crate::document_artifacts::{BlobMaintenanceError, DocumentError};
use crate::document_storage::{bounded, valid_key, OPERATION_TIMEOUT};
use reqwest::{Method, StatusCode};
use serde::Deserialize;
use tokio::time::Instant;

#[derive(Deserialize)]
struct Reply {
    data: Deletion,
    error: Option<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Deletion {
    deleted: bool,
    generation: u64,
    fence_version: u64,
    key: String,
}

#[derive(Debug)]
pub(crate) struct ConfirmedDeletion {
    key: String,
    generation: u64,
    namespace: String,
}

impl ConfirmedDeletion {
    // formal: core — Compare the receipt and the claim. | rules::acknowledge_delete
    pub(crate) fn matches(&self, key: &str, generation: u64, namespace: &str) -> bool {
        crate::rules::acknowledge_delete(
            (&self.key, self.generation, &self.namespace),
            (key, generation, namespace),
        )
        .is_ok()
    }

    #[cfg(test)]
    pub(crate) fn fixture(key: String, generation: u64, namespace: String) -> Self {
        Self {
            key,
            generation,
            namespace,
        }
    }
}

// formal: blocked — serde_json::from_slice supplies the acknowledgement fields to confirmed_delete, which compares the actual key and generation to the request.
fn verify(body: &[u8], key: &str, generation: u64) -> Result<(), DocumentError> {
    let reply: Reply = serde_json::from_slice(body).map_err(|_| DocumentError::Corrupt)?;
    crate::rules::confirmed_delete(
        reply.error.is_some(),
        reply.data.deleted,
        (&reply.data.key, reply.data.generation),
        (key, generation),
        reply.data.fence_version,
    )
}

impl StorageMaintenance {
    // formal: blocked — url::Url path and query APIs encode the generation and object key. tokio::time::timeout_at and reqwest::Response supply the observed delete result. delete_generation and deletion_receipt check the fence and receipt.
    pub(crate) async fn delete_fenced(
        &self,
        key: &str,
        generation: u64,
    ) -> Result<ConfirmedDeletion, BlobMaintenanceError> {
        if !self.enabled {
            return Err(DocumentError::Unavailable.into());
        }
        if !valid_key(key) || !crate::rules::delete_generation(generation) {
            return Err(DocumentError::Invalid.into());
        }
        let deadline = Instant::now() + OPERATION_TIMEOUT;
        tokio::time::timeout_at(deadline, async {
            let mut url = self.objects.clone();
            url.path_segments_mut()
                .map_err(|_| DocumentError::Unavailable)?
                .push("fenced-v2");
            url.query_pairs_mut()
                .append_pair("key", key)
                .append_pair("mutationGeneration", &generation.to_string());
            let response = self.send(Method::DELETE, url, deadline).await?;
            if response.status() != StatusCode::OK {
                return Err(unavailable(&response));
            }
            verify(&bounded(response, 16 * 1024).await?, key, generation)?;
            Ok(ConfirmedDeletion {
                key: key.into(),
                generation,
                namespace: self.namespace_sha256(),
            })
        })
        .await
        .map_err(|_| BlobMaintenanceError::from(DocumentError::Unavailable))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_delete_receipt_must_prove_the_requested_generation_and_fence() {
        let exact = br#"{"data":{"deleted":true,"generation":3,"fenceVersion":2,"key":"fixture"},"error":null}"#;
        assert_eq!(verify(exact, "fixture", 3), Ok(()));
        assert_eq!(verify(exact, "fixture", 4), Err(DocumentError::Corrupt));
        for body in [
            &br#"{"data":{"deleted":true,"generation":3,"fenceVersion":1,"key":"fixture"}}"#[..],
            &br#"{"data":{"deleted":true,"generation":3,"key":"fixture"}}"#[..],
            br#"{"data":{"deleted":false,"generation":3,"fenceVersion":2,"key":"fixture"}}"#,
            br#"{"data":{"deleted":true,"generation":3,"fenceVersion":2}}"#,
            br#"{"data":{"deleted":true,"generation":3,"fenceVersion":2,"key":"different"}}"#,
            br#"{"data":{"deleted":true,"generation":3,"fenceVersion":2,"key":"fixture"},"error":{"code":"refused"}}"#,
        ] {
            assert_eq!(verify(body, "fixture", 3), Err(DocumentError::Corrupt));
        }
    }
}
