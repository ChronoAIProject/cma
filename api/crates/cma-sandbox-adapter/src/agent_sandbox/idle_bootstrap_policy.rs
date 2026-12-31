//! Admission of observations from the retained idle-bootstrap process.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("idle_bootstrap_policy_spec.rs");

use super::target_startup_policy::startup_image_bytes_match_at;

#[cfg_attr(verus_keep_ghost, verus_verify)]
const SUPPORTED_IMAGE: &[u8; 72] =
    b"@sha256:3c5bccfabe8d20bd1fb5900cbfb2958878a316d75cfd1d186bcbfcf91c6fbf28";
#[cfg_attr(verus_keep_ghost, verus_verify)]
const SUPPORTED_BINARY: &str = "5a39d8c147fb9061e85831aa5fc7f42c405374719c4bc6d040e94dd2f997939b";

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures idle_bootstrap_image_rule(image@, result)))]
pub fn idle_bootstrap_image(image: &[u8]) -> bool {
    image.len() >= SUPPORTED_IMAGE.len()
        && startup_image_bytes_match_at(image, image.len() - SUPPORTED_IMAGE.len(), SUPPORTED_IMAGE)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures idle_bootstrap_state_rule(started, waiting, terminated, restarts, last_exit, result)))]
pub fn idle_bootstrap_state(
    started: bool,
    waiting: bool,
    terminated: bool,
    restarts: i32,
    last_exit: Option<(Option<&str>, i32, bool)>,
) -> bool {
    started
        && !waiting
        && !terminated
        && restarts > 0
        && matches!(last_exit, Some((Some(reason), 2, true)) if reason == "Error")
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures idle_bootstrap_container_id_rule(length, result)))]
pub fn idle_bootstrap_container_id(length: usize) -> bool {
    (1..=512).contains(&length)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures idle_bootstrap_status_rule(observed, result)))]
pub fn idle_bootstrap_status(observed: Option<&str>) -> bool {
    matches!(observed, Some(status) if status == "idle")
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures idle_bootstrap_proof_rule(version, ticks, binary@, process@, result)))]
pub fn idle_bootstrap_proof(version: u32, ticks: u64, binary: &str, process: &[u8]) -> bool {
    version == 1 && ticks > 0 && binary == SUPPORTED_BINARY && process.len() == 64 && process.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == idle_bootstrap_hex(*byte)))]
        |byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte),
    )
}
