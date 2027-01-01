#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("upload_policy_spec.rs");

// Generation zero returns 412 for an existing live object. https://cloud.google.com/storage/docs/request-preconditions#special-case
#[cfg_attr(verus_keep_ghost, verus_spec(conflict => ensures custody_generation_conflict_rule(status, conflict)))]
pub fn custody_generation_conflict(status: u16) -> bool {
    status == 412
}

// Rule — A create attempt needs the configured retirement operation and its separate write credential.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures custody_upload_authority_rule(operation, expected, writer, allowed)))]
pub fn custody_upload_authorized(operation: &str, expected: &str, writer: bool) -> bool {
    operation == expected && writer
}

// RFC 9110 §15.3 assigns the 2xx range to successful HTTP responses.
#[cfg_attr(verus_keep_ghost, verus_spec(success => ensures custody_http_success_rule(status, success)))]
pub fn custody_http_success(status: u16) -> bool {
    matches!(status, 200..=299)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CustodyUploadDisposition<T> {
    Reconcile,
    BoundThenReconcile(T),
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures custody_upload_disposition_rule(reply, result)))]
pub fn custody_upload_disposition<T>(reply: Option<(u16, T)>) -> CustodyUploadDisposition<T> {
    match reply {
        None => CustodyUploadDisposition::Reconcile,
        Some((status, body))
            if custody_http_success(status) || custody_generation_conflict(status) =>
        {
            CustodyUploadDisposition::BoundThenReconcile(body)
        }
        Some(_) => CustodyUploadDisposition::Refuse,
    }
}
