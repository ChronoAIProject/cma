#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("target_startup_policy_spec.rs");

/// The desired active state in https://github.com/kubernetes-sigs/agent-sandbox/blob/main/api/v1beta1/sandbox_types.go.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const RUNNING: &str = "Running";

// Rule — A target startup observation requires a nonempty admitted Sandbox UID and a nonzero generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_expectation_rule(sandbox_uid, generation, result)))]
pub fn startup_expectation_present(sandbox_uid: &str, generation: u64) -> bool {
    !sandbox_uid.is_empty() && generation != 0
}

// Rule — Only the live Sandbox with the exact admitted UID and desired Running mode can establish an exit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_subject_rule(
    deleting, observed_uid, operating_mode, target_uid, result
)))]
pub fn startup_subject_matches(
    deleting: bool,
    observed_uid: Option<&str>,
    operating_mode: Option<&str>,
    target_uid: &str,
) -> bool {
    !deleting && observed_uid == Some(target_uid) && operating_mode == Some(RUNNING)
}

// Rule — Bind both the observed generation and exact image annotation to the admitted revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_revision_rule(
    observed_generation, target_generation, observed_image, target_image, result
)))]
pub fn startup_revision_matches(
    observed_generation: u64,
    target_generation: u64,
    observed_image: Option<&str>,
    target_image: &str,
) -> bool {
    observed_generation == target_generation && observed_image == Some(target_image)
}

// Rule — Take the exact observed Pod UID only while the Pod is live and its UID is nonempty.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_live_pod_uid_rule(deleting, observed, result)))]
pub fn startup_live_pod_uid(deleting: bool, observed: Option<&str>) -> Option<&str> {
    match observed {
        Some(uid) if !deleting && !uid.is_empty() => Some(uid),
        _ => None,
    }
}

pub type StartupTemplateContainer<'a> = (Option<&'a str>, Option<&'a str>);

// Rule — A single observed template entry must pair the exact runtime name with the exact image.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_template_image_rule(containers@, target, result)))]
pub fn startup_template_has_runtime_image(
    containers: &[StartupTemplateContainer<'_>],
    target: &str,
) -> bool {
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= containers.len(),
            forall |i: int| 0 <= i < index ==>
                !startup_template_entry(#[trigger] containers@[i], target),
        decreases containers.len() - index,
    ))]
    for index in 0..containers.len() {
        let (name, image) = containers[index];
        if name == Some("runtime") && image == Some(target) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(exists |i: int| 0 <= i < containers@.len()
                    && startup_template_entry(#[trigger] containers@[i], target)) by {
                    assert(0 <= (index as int) < containers@.len());
                    assert(startup_template_entry(containers@[index as int], target));
                };
            }
            return true;
        }
    }
    false
}

// Rule — Retain only the observed nonempty container ID from a finished nonzero exit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_exit_container_rule(
    observed_id, exit_code, finished, result
)))]
pub fn startup_exit_container(
    observed_id: Option<&str>,
    exit_code: i32,
    finished: bool,
) -> Option<&str> {
    match observed_id {
        Some(id) if !id.is_empty() && exit_code != 0 && finished => Some(id),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum TerminationSource {
    Current,
    Prior,
    Refuse,
}

// Rule — Use the current termination when present and consistent with the nonempty active container ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_termination_source_rule(
    active_id, current_id, result
)))]
pub fn startup_termination_source(
    active_id: Option<&str>,
    current_id: Option<Option<&str>>,
) -> TerminationSource {
    match (active_id, current_id) {
        (_, None) => TerminationSource::Prior,
        (Some(active), Some(current)) if !active.is_empty() => match current {
            Some(terminated) if terminated == active => TerminationSource::Current,
            _ => TerminationSource::Refuse,
        },
        (_, Some(_)) => TerminationSource::Current,
    }
}

// Rule — Select the first observed name equal to the runtime container name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_runtime_index_rule(names@, result)))]
pub fn startup_runtime_index(names: &[&str]) -> Option<usize> {
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= names.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] names@[i]@ != "runtime"@,
        decreases names.len() - index,
    ))]
    for index in 0..names.len() {
        if names[index] == "runtime" {
            return Some(index);
        }
    }
    None
}

// Rule — The Pod spec must name the admitted image exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_spec_image_rule(observed, target, result)))]
pub fn startup_spec_image_matches(observed: &str, target: &str) -> bool {
    observed == target
}

// Rule — Only a runtime that has not reported ready can provide startup-exit evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_unready_rule(ready, result)))]
pub fn startup_runtime_unready(ready: bool) -> bool {
    !ready
}

// Rule — An exact byte match must fit at the requested byte offset.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_match_at_rule(input@, offset as int, expected@, result)))]
pub fn startup_image_bytes_match_at(input: &[u8], offset: usize, expected: &[u8]) -> bool {
    if offset > input.len() || expected.len() > input.len() - offset {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant offset <= input.len(), expected.len() <= input.len() - offset,
            index <= expected.len(),
            forall |i: int| 0 <= i < index ==> input@[offset + i] == #[trigger] expected@[i],
        decreases expected.len() - index,
    ))]
    for index in 0..expected.len() {
        if input[offset + index] != expected[index] {
            return false;
        }
    }
    true
}

// Rule — Return the byte after the last at-sign, or the start when no at-sign was observed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_digest_suffix_rule(input@, result as int)))]
pub fn startup_image_digest_suffix(input: &[u8]) -> usize {
    let mut offset = input.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant offset <= input.len(),
            forall |i: int| offset <= i < input.len() ==> #[trigger] input@[i] != b'@',
        decreases offset,
    ))]
    while offset > 0 {
        if input[offset - 1] == b'@' {
            return offset;
        }
        offset -= 1;
    }
    0
}

// OCI Image Spec digest encoding: https://github.com/opencontainers/image-spec/blob/v1.1.1/descriptor.md#sha-256
// Rule — A qualified target ends in @sha256: and exactly 64 lowercase hexadecimal bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_target_digest_rule(target@, result)))]
pub fn startup_target_digest_offset(target: &[u8]) -> Option<usize> {
    let marker = [b'@', b's', b'h', b'a', b'2', b'5', b'6', b':'];
    if target.len() < 72 {
        return None;
    }
    let start = target.len() - 72;
    if !startup_image_bytes_match_at(target, start, &marker) {
        return None;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant target.len() >= 72, start + 72 == target.len(),
            startup_bytes_at(target@, start as int, startup_digest_marker()),
            start + 8 <= index <= target.len(),
            forall |i: int| start + 8 <= i < index ==> startup_digest_hex(#[trigger] target@[i]),
        decreases target.len() - index,
    ))]
    for index in (start + 8)..target.len() {
        let byte = target[index];
        if !byte.is_ascii_digit() && !(b'a'..=b'f').contains(&byte) {
            return None;
        }
    }
    Some(start + 1)
}

// Kubelet passes CRI ImageRef into ImageID: https://github.com/kubernetes/kubernetes/blob/v1.34.0/pkg/kubelet/kuberuntime/kuberuntime_container.go#L671
// Rule — Consume at most one of the original CRI compatibility prefixes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_image_offset_rule(observed@, result as int)))]
pub fn startup_observed_image_offset(observed: &[u8]) -> usize {
    let pullable: &[u8] = "docker-pullable://".as_bytes();
    let containerd: &[u8] = "containerd://".as_bytes();
    let docker: &[u8] = "docker://".as_bytes();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("docker-pullable://");
        reveal_strlit("containerd://");
        reveal_strlit("docker://");
        assert("docker-pullable://".spec_bytes().len() == 18) by (compute);
        assert("containerd://".spec_bytes().len() == 13) by (compute);
        assert("docker://".spec_bytes().len() == 9) by (compute);
    }
    if startup_image_bytes_match_at(observed, 0, pullable) {
        pullable.len()
    } else if startup_image_bytes_match_at(observed, 0, containerd) {
        containerd.len()
    } else if startup_image_bytes_match_at(observed, 0, docker) {
        docker.len()
    } else {
        0
    }
}

// Rule — Accept a nonempty observation when the target is qualified and the full image or final digest matches.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_image_id_rule(observed@, target@, result)))]
pub fn startup_image_id_matches(observed: &[u8], target: &[u8]) -> bool {
    let Some(digest) = startup_target_digest_offset(target) else {
        return false;
    };
    if observed.is_empty() {
        return false;
    }
    let offset = startup_observed_image_offset(observed);
    if observed.len() - offset == target.len() && startup_image_bytes_match_at(observed, offset, target) {
        return true;
    }
    let image = &observed[offset..];
    let suffix = startup_image_digest_suffix(image);
    let target_digest = &target[digest..];
    image.len() - suffix == target_digest.len() && startup_image_bytes_match_at(image, suffix, target_digest)
}
