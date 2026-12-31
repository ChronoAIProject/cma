use cma_sandbox_adapter::idle_bootstrap_policy::*;
use vstd::prelude::*;

verus! {

pub fn idle_image_requires_the_exact_final_suffix(image: &[u8]) {
    let observed = idle_bootstrap_image(image);
    let exact = idle_bootstrap_image(b"@sha256:3c5bccfabe8d20bd1fb5900cbfb2958878a316d75cfd1d186bcbfcf91c6fbf28");
    let short = idle_bootstrap_image(b"repo");
    assert(exact && !short && (observed ==> image.len() >= 72)); // checks idle_bootstrap_image_rule with idle_bootstrap::idle_image_requires_the_exact_final_suffix in idle_bootstrap::idle_bootstrap_checks_the_original_runtime_state
}

pub fn idle_status_requires_the_exact_prior_exit() {
    proof { reveal_strlit("Error"); reveal_strlit("Completed"); }
    let exact = idle_bootstrap_state(true, false, false, 1, Some((Some("Error"), 2, true)));
    let no_start = idle_bootstrap_state(false, false, false, 1, Some((Some("Error"), 2, true)));
    let waiting = idle_bootstrap_state(true, true, false, 1, Some((Some("Error"), 2, true)));
    let terminated = idle_bootstrap_state(true, false, true, 1, Some((Some("Error"), 2, true)));
    let first = idle_bootstrap_state(true, false, false, 0, Some((Some("Error"), 2, true)));
    let no_exit = idle_bootstrap_state(true, false, false, 1, None);
    let wrong_exit = idle_bootstrap_state(true, false, false, 1, Some((Some("Error"), 1, true)));
    let wrong_reason = idle_bootstrap_state(true, false, false, 1, Some((Some("Completed"), 2, true)));
    let no_finish = idle_bootstrap_state(true, false, false, 1, Some((Some("Error"), 2, false)));
    assert(exact && !no_start && !waiting && !terminated && !first && !no_exit && !wrong_exit && !wrong_reason && !no_finish); // checks idle_bootstrap_state_rule with idle_bootstrap::idle_status_requires_the_exact_prior_exit in idle_bootstrap::idle_bootstrap_checks_the_original_runtime_state
}

pub fn idle_container_id_has_both_byte_bounds() {
    let minimum = idle_bootstrap_container_id(1);
    let maximum = idle_bootstrap_container_id(512);
    let missing = idle_bootstrap_container_id(0);
    let long = idle_bootstrap_container_id(513);
    assert(minimum && maximum && !missing && !long); // checks idle_bootstrap_container_id_rule with idle_bootstrap::idle_container_id_has_both_byte_bounds in idle_bootstrap::idle_bootstrap_checks_the_original_runtime_state
}

pub fn idle_process_requires_the_exact_status() {
    proof { reveal_strlit("idle"); reveal_strlit("other"); }
    let idle = idle_bootstrap_status(Some("idle"));
    let other = idle_bootstrap_status(Some("other"));
    let none = idle_bootstrap_status(None);
    assert(idle && !other && !none); // checks idle_bootstrap_status_rule with idle_bootstrap::idle_process_requires_the_exact_status in idle_bootstrap::idle_bootstrap_checks_the_received_process_evidence
}

pub fn idle_process_proof_checks_version_ticks_and_both_digests() {
    let binary = "5a39d8c147fb9061e85831aa5fc7f42c405374719c4bc6d040e94dd2f997939b";
    proof { reveal_strlit("5a39d8c147fb9061e85831aa5fc7f42c405374719c4bc6d040e94dd2f997939b"); reveal_strlit("other"); }
    let digest = [b'0'; 64];
    proof { assert(forall |i: int| 0 <= i < 64 ==> #[trigger] digest@[i] == b'0'); }
    let exact = idle_bootstrap_proof(1, 1, binary, &digest);
    let no_ticks = idle_bootstrap_proof(1, 0, binary, &digest);
    let wrong_version = idle_bootstrap_proof(2, 1, binary, &digest);
    let wrong_binary = idle_bootstrap_proof(1, 1, "other", &digest);
    let short = idle_bootstrap_proof(1, 1, binary, b"0");
    let upper_digest = [b'F'; 64];
    proof { assert(upper_digest@[0] == b'F'); }
    let upper = idle_bootstrap_proof(1, 1, binary, &upper_digest);
    assert(exact && !no_ticks && !wrong_version && !wrong_binary && !short && !upper); // checks idle_bootstrap_proof_rule with idle_bootstrap::idle_process_proof_checks_version_ticks_and_both_digests in idle_bootstrap::idle_bootstrap_checks_the_received_process_evidence
}

}
