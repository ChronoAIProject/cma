//! Server-owned operation and child profile keys for runtime canary admission.

mod to_cma_core_store;
pub(crate) use to_cma_core_store::is_reserved;
use to_cma_core_store::INTERNAL_KEY_BYTES;
use to_cma_core_store::OPERATION_PREFIX;
mod to_cma_platform;
pub(crate) use to_cma_platform::operation_id;
pub(crate) use to_cma_platform::profile_key;

const OPERATION_ID_BYTES: usize = 32;

pub(super) fn admission_key(id: &str) -> String {
    let prefix = format!("{OPERATION_PREFIX}{id}");
    let padding = ".".repeat(INTERNAL_KEY_BYTES - prefix.len());
    format!("{prefix}{padding}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canary_keys_are_outside_public_admission_and_child_keys_are_bounded() {
        let id = "d".repeat(OPERATION_ID_BYTES);
        let key = admission_key(&id);
        assert_eq!(operation_id(&key), Some(id.as_str()));
        assert!(!layer2_core::operation::valid_idempotency_key(
            key.as_bytes()
        ));
        assert!(!is_reserved(&format!("{OPERATION_PREFIX}{id}")));
        let mut damaged = key;
        damaged.pop();
        damaged.push('!');
        assert!(is_reserved(&damaged));
        assert_eq!(operation_id(&damaged), None);
        for kind in ["agent", "workspace", "sandbox"] {
            let key = profile_key(&id, kind);
            assert!(key.len() < 256);
            assert_eq!(key, format!("runtime-canary-profile:{id}:{kind}"));
        }
    }
}
