use cma_sandbox_adapter::target_startup_policy::{
    startup_exit_container, startup_expectation_present, startup_live_pod_uid,
    startup_revision_matches, startup_subject_matches, startup_template_has_runtime_image,
    startup_image_digest_suffix, startup_image_bytes_match_at, startup_observed_image_offset, startup_image_id_matches, startup_runtime_index,
    startup_runtime_unready, startup_spec_image_matches, startup_termination_source,
    startup_target_digest_offset, StartupTemplateContainer, TerminationSource,
    startup_bytes_at, startup_digest_marker, startup_digest_suffix_rule, startup_exact_suffix, startup_target_qualified,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_startup_expectation(uid: &str, generation: u64) {
    let result = startup_expectation_present(uid, generation);
    assert(!result == (uid@.len() == 0 || generation == 0)); // checks startup_expectation_rule with target_startup::check_startup_expectation in target_startup_policy_refuses_unbound_or_unfinished_evidence

    let present = startup_expectation_present("uid", 1);
    let no_generation = startup_expectation_present("uid", 0);
    let no_uid = startup_expectation_present("", 1);
    proof {
        reveal_strlit("uid");
        reveal_strlit("");
    }
    assert(present && !no_generation && !no_uid);
}

pub fn check_startup_subject(
    deleting: bool, uid: Option<&str>, mode: Option<&str>, target: &str,
) {
    let result = startup_subject_matches(deleting, uid, mode, target);
    let ghost subject = match (uid, mode) {
        (Some(uid), Some(mode)) =>
            (uid@, mode@) == (target@, seq!['R', 'u', 'n', 'n', 'i', 'n', 'g']),
        _ => false,
    };
    proof {
        reveal_strlit("Running");
        assert("Running"@ =~= seq!['R', 'u', 'n', 'n', 'i', 'n', 'g']);
    }
    assert(result == (subject && !deleting)); // checks startup_subject_rule with target_startup::check_startup_subject in target_startup_policy_refuses_unbound_or_unfinished_evidence

    let running = startup_subject_matches(false, Some("uid"), Some("Running"), "uid");
    let deleting = startup_subject_matches(true, Some("uid"), Some("Running"), "uid");
    let suspended = startup_subject_matches(false, Some("uid"), Some("Suspended"), "uid");
    let foreign = startup_subject_matches(false, Some("other"), Some("Running"), "uid");
    proof {
        reveal_strlit("Suspended");
        reveal_strlit("other");
        reveal_strlit("uid");
    }
    assert(running && !deleting && !suspended && !foreign);
}

pub fn check_startup_revision(observed: u64, generation: u64, image: Option<&str>, target: &str) {
    let result = startup_revision_matches(observed, generation, image, target);
    let ghost different = match image {
        Some(label) => label@ != target@,
        None => true,
    };
    assert(!result == (observed != generation || different)); // checks startup_revision_rule with target_startup::check_startup_revision in target_startup_revision_and_live_pod_evidence
    let exact = startup_revision_matches(6, 6, Some("image"), "image");
    let stale = startup_revision_matches(5, 6, Some("image"), "image");
    let wrong_image = startup_revision_matches(6, 6, Some("other"), "image");
    proof {
        reveal_strlit("image");
        reveal_strlit("other");
    }
    assert(exact && !stale && !wrong_image);
}

pub fn check_startup_live_pod_uid(deleting: bool, uid: Option<&str>) {
    let result = startup_live_pod_uid(deleting, uid);
    let ghost empty = uid is None || uid->Some_0@.len() == 0;
    let ghost bound = result is Some && uid is Some && result->Some_0@ == uid->Some_0@;
    assert(if deleting || empty { result is None } else { bound }); // checks startup_live_pod_uid_rule with target_startup::check_startup_live_pod_uid in target_startup_revision_and_live_pod_evidence
    let exact = startup_live_pod_uid(false, Some("pod"));
    let removed = startup_live_pod_uid(true, Some("pod"));
    let empty_uid = startup_live_pod_uid(false, Some(""));
    proof {
        reveal_strlit("pod");
        reveal_strlit("");
    }
    assert(exact is Some && exact->Some_0@ == "pod"@ && removed is None && empty_uid is None);
}

pub fn check_startup_template_image(containers: &[StartupTemplateContainer<'_>], target: &str) {
    let result = startup_template_has_runtime_image(containers, target);
    proof {
        reveal_strlit("runtime");
        assert("runtime"@ =~= seq!['r', 'u', 'n', 't', 'i', 'm', 'e']);
    }
    let ghost no_match = forall |i: int| 0 <= i < containers@.len() ==> {
        let (name, image) = #[trigger] containers@[i];
        match (name, image) {
            (Some(name), Some(image)) =>
                name@ != seq!['r', 'u', 'n', 't', 'i', 'm', 'e'] || image@ != target@,
            _ => true,
        }
    };
    assert(!result == no_match); // checks startup_template_image_rule with target_startup::check_startup_template_image in target_startup_requires_one_exact_template_entry

    let exact: &[StartupTemplateContainer<'_>] = &[(Some("runtime"), Some("image"))];
    let split: &[StartupTemplateContainer<'_>] = &[
        (Some("sidecar"), Some("image")), (Some("runtime"), Some("other")),
    ];
    let accepted = startup_template_has_runtime_image(exact, "image");
    let refused = startup_template_has_runtime_image(split, "image");
    proof {
        reveal_strlit("image");
        reveal_strlit("other");
        reveal_strlit("sidecar");
        assert(exact@[0] == (Some("runtime"), Some("image")));
        assert(split@[0] == (Some("sidecar"), Some("image")));
        assert(split@[1] == (Some("runtime"), Some("other")));
    }
    assert(accepted && !refused);
}

pub fn check_startup_exit_container(observed: Option<&str>, code: i32, finished: bool) {
    let result = startup_exit_container(observed, code, finished);
    let ghost expected = match observed {
        Some(id) if finished && (code < 0 || code > 0) && id@.len() != 0 => Some(id),
        _ => None,
    };
    assert(result == expected); // checks startup_exit_container_rule with target_startup::check_startup_exit_container in target_startup_policy_refuses_unbound_or_unfinished_evidence

    let failed = startup_exit_container(Some("uid"), -1, true);
    let unfinished = startup_exit_container(Some("uid"), 1, false);
    let successful = startup_exit_container(Some("uid"), 0, true);
    let missing = startup_exit_container(None, 1, true);
    proof { reveal_strlit("uid"); }
    assert(failed == Some("uid"));
    assert(unfinished.is_none() && successful.is_none() && missing.is_none());
}

pub fn check_startup_termination_source(active_id: Option<&str>, current_id: Option<Option<&str>>) {
    let result = startup_termination_source(active_id, current_id);
    let ghost unbound = active_id is None || active_id->Some_0@.len() == 0;
    let ghost equal = active_id is Some && current_id is Some && current_id->Some_0 is Some
        && active_id->Some_0@ == current_id->Some_0->Some_0@;
    let ghost valid = match result {
        TerminationSource::Prior => current_id is None,
        TerminationSource::Current => current_id is Some && (unbound || equal),
        TerminationSource::Refuse => current_id is Some && !unbound && !equal,
    };
    assert(valid); // checks startup_termination_source_rule with target_startup::check_startup_termination_source in target_startup_prefers_current_termination_without_fallback
    let absent = startup_termination_source(Some("active"), None);
    let missing = startup_termination_source(Some("active"), Some(None));
    let current = startup_termination_source(Some("active"), Some(Some("active")));
    proof { reveal_strlit("active"); }
    assert(absent is Prior && missing is Refuse && current is Current);
}

pub fn check_runtime_index(names: &[&str]) {
    let result = startup_runtime_index(names);
    let ghost runtime = seq!['r', 'u', 'n', 't', 'i', 'm', 'e'];
    proof {
        reveal_strlit("runtime");
        assert("runtime"@ =~= runtime);
    }
    let ghost exact = match result {
        Some(i) if i < names@.len() => names@[i as int]@ == runtime
            && (forall |j: int| 0 <= j < i ==> #[trigger] names@[j]@ != runtime),
        Some(_) => false,
        None => forall |j: int| 0 <= j < names@.len() ==> #[trigger] names@[j]@ != runtime,
    };
    assert(exact); // checks startup_runtime_index_rule with target_startup::check_runtime_index in target_startup_runtime_name_image_and_readiness_are_exact
    let accepted = startup_runtime_index(&["runtime"]);
    let refused = startup_runtime_index(&[]);
    assert(accepted == Some(0));
    assert(refused.is_none());
}

pub fn check_spec_image(observed: &str, target: &str) {
    let matches = startup_spec_image_matches(observed, target);
    assert(!matches == (observed@ != target@)); // checks startup_spec_image_rule with target_startup::check_spec_image in target_startup_runtime_name_image_and_readiness_are_exact
    let same = startup_spec_image_matches("image", "image");
    let other = startup_spec_image_matches("image", "Image");
    proof { reveal_strlit("image"); reveal_strlit("Image"); }
    assert(same && !other);
}

pub fn check_unready(ready: bool) {
    let eligible = startup_runtime_unready(ready);
    assert(eligible == (ready == false)); // checks startup_unready_rule with target_startup::check_unready in target_startup_runtime_name_image_and_readiness_are_exact
    let waiting = startup_runtime_unready(false);
    let running = startup_runtime_unready(true);
    assert(waiting && !running);
}

pub fn check_match_at(input: &[u8], start: usize, expected: &[u8]) {
    let result = startup_image_bytes_match_at(input, start, expected);
    let ghost fits = start + expected@.len() <= input@.len();
    let ghost agrees = forall |i: int| 0 <= i < expected@.len() && start + i < input@.len()
        ==> input@[start + i] == #[trigger] expected@[i];
    assert(result == (fits && agrees)); // checks startup_match_at_rule with target_startup::check_match_at in target_startup_accepts_only_exact_qualified_image_ids
    let bytes = [b'x', b'y'];
    let expected = [b'y'];
    proof { assert(bytes@[1] == expected@[0]); }
    let inside = startup_image_bytes_match_at(&bytes, 1, &expected);
    let beyond = startup_image_bytes_match_at(&bytes, 2, &expected);
    assert(inside && !beyond);
}

pub fn check_digest_suffix(input: &[u8]) {
    let result = startup_image_digest_suffix(input);
    let ghost exact = result <= input@.len()
        && (result == 0 || input@[result as int - 1] == b'@')
        && (forall |i: int| result <= i < input@.len() ==> #[trigger] input@[i] != b'@');
    assert(exact); // checks startup_digest_suffix_rule with target_startup::check_digest_suffix in target_startup_accepts_only_exact_qualified_image_ids
    let repeated = [b'@', b'a', b'@', b'b'];
    let plain = [b'b'];
    let last = startup_image_digest_suffix(&repeated);
    let absent = startup_image_digest_suffix(&plain);
    proof {
        if last < 3 { assert(repeated@[2] == b'@'); }
        if last == 4 { assert(repeated@[3] == b'b'); }
        if absent == 1 { assert(plain@[0] == b'b'); }
    }
    assert(last == 3 && absent == 0);
}

fn qualified_manifest() -> (bytes: [u8; 72])
    ensures bytes@.take(8) == startup_digest_marker(),
        forall |i: int| 8 <= i < 72 ==> #[trigger] bytes@[i] == b'0',
{
    let mut bytes = [b'0'; 72];
    bytes[0] = b'@';
    bytes[1] = b's';
    bytes[2] = b'h';
    bytes[3] = b'a';
    bytes[4] = b'2';
    bytes[5] = b'5';
    bytes[6] = b'6';
    bytes[7] = b':';
    assert(bytes@.take(8) =~= startup_digest_marker());
    bytes
}

pub fn check_target_digest(target: &[u8]) {
    let result = startup_target_digest_offset(target);
    let ghost valid = target@.len() >= 72
        && startup_bytes_at(target@, target@.len() - 72,
            seq![b'@', b's', b'h', b'a', b'2', b'5', b'6', b':'])
        && (forall |i: int| target@.len() - 64 <= i < target@.len() ==> {
            let b = #[trigger] target@[i];
            b'0' <= b <= b'9' || b'a' <= b <= b'f'
        });
    assert(result.is_some() == valid && (result is Some ==> result->Some_0 + 71 == target@.len())); // checks startup_target_digest_rule with target_startup::check_target_digest in target_startup_accepts_only_exact_qualified_image_ids
    let valid = qualified_manifest();
    let right = startup_target_digest_offset(&valid);
    let wrong = startup_target_digest_offset(&[b'0'; 71]);
    assert(right == Some(1) && wrong.is_none());
}

pub fn check_cri_offset(image: &[u8]) {
    let result = startup_observed_image_offset(image);
    let ghost pullable = startup_bytes_at(image@, 0, "docker-pullable://".spec_bytes());
    let ghost containerd = startup_bytes_at(image@, 0, "containerd://".spec_bytes());
    let ghost docker = startup_bytes_at(image@, 0, "docker://".spec_bytes());
    let ghost exact = (pullable ==> result == 18)
        && (!pullable && containerd ==> result == 13)
        && (!pullable && !containerd && docker ==> result == 9)
        && (!pullable && !containerd && !docker ==> result == 0);
    assert(exact); // checks startup_image_offset_rule with target_startup::check_cri_offset in target_startup_accepts_only_exact_qualified_image_ids
    let docker = "docker://".as_bytes();
    proof {
        reveal_strlit("docker-pullable://");
        reveal_strlit("containerd://");
        reveal_strlit("docker://");
        assert(docker@ =~= "docker://".spec_bytes());
        assert(startup_bytes_at(docker@, 0, "docker://".spec_bytes()));
    }
    let exact = startup_observed_image_offset(docker);
    let other = startup_observed_image_offset(&[b'x']);
    assert(exact == 9 && other == 0);
}

pub fn check_observed_image(image: &[u8], target: &[u8]) {
    let accepted = startup_image_id_matches(image, target);
    let start = startup_observed_image_offset(image);
    let ghost content = image@.subrange(start as int, image@.len() as int);
    let ghost manifest = if target@.len() >= 71 {
        target@.subrange(target@.len() - 71, target@.len() as int)
    } else {
        Seq::empty()
    };
    let ghost agrees = startup_exact_suffix(image@, start as int, target@)
        || exists |offset: int| #[trigger] startup_digest_suffix_rule(content, offset)
            && startup_exact_suffix(content, offset, manifest);
    assert(accepted == (image@.len() != 0 && startup_target_qualified(target@) && agrees)); // checks startup_image_id_rule with target_startup::check_observed_image in target_startup_accepts_only_exact_qualified_image_ids
    let qualified = qualified_manifest();
    let prefix = startup_observed_image_offset(&qualified);
    proof {
        assert(qualified@.len() == 72);
        assert(qualified@[0] == b'@');
        reveal_strlit("docker-pullable://");
        reveal_strlit("containerd://");
        reveal_strlit("docker://");
        assert("docker-pullable://".spec_bytes()[0] == b'd') by (compute);
        assert("containerd://".spec_bytes()[0] == b'c') by (compute);
        assert("docker://".spec_bytes()[0] == b'd') by (compute);
        assert(!(startup_bytes_at(qualified@, 0, "docker-pullable://".spec_bytes())));
        assert(!(startup_bytes_at(qualified@, 0, "containerd://".spec_bytes())));
        assert(!(startup_bytes_at(qualified@, 0, "docker://".spec_bytes())));
        assert(prefix == 0);
        assert(startup_target_qualified(qualified@));
        assert(startup_exact_suffix(qualified@, 0, qualified@));
    }
    let exact = startup_image_id_matches(&qualified, &qualified);
    let short = [b'0'; 71];
    let unqualified = startup_image_id_matches(&short, &short);
    assert(exact && !unqualified);
}

}
