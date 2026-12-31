use cma_usage::measured_batch_proofs::MetricKind;
use cma_usage::sample_custody_proofs::*;
use cma_usage::sandbox_metrics::measured_evidence::EvidenceError;
use cma_usage::Range;
use vstd::prelude::*;

verus! {

fn verifies_exact_binding_coordinates() {
    proof {
        reveal_strlit("binding");
        reveal_strlit("owner");
        reveal_strlit("sandbox");
        reveal_strlit("cluster");
        reveal_strlit("system");
        reveal_strlit("pod");
        reveal_strlit("container");
        reveal_strlit("volume");
    }
    let mut binding = BindingSource {
        id: "binding", schema: 1, revision: 1, proof_version: 1, proof: BindingProof::Verified,
        owner: "owner", sandbox: "sandbox", cluster: "cluster", namespace: "system",
        lane: BindingLane::Compute, runtime_generation: Some(4), pod_uid: Some("pod"),
        container_id: Some("container"), volume_uid: "volume",
    };
    let admitted = prepare_physical_identity(&binding, 1, MetricKind::Cpu);
    let zero_mapping = prepare_physical_identity(&binding, 0, MetricKind::Cpu);
    binding.runtime_generation = Some(0);
    let zero_generation = prepare_physical_identity(&binding, 1, MetricKind::Cpu);
    assert((admitted matches Ok(PhysicalPlan::Compute { pod_uid, container_id }) && pod_uid@ == "pod"@ && container_id@ == "container"@) && (zero_mapping matches Err(EvidenceError::Attribution)) && (zero_generation matches Err(EvidenceError::Attribution))); // checks physical_binding_rule as sample_custody_binding with sample_custody_client::verifies_exact_binding_coordinates in sandbox_metrics::measured_evidence::tests::container_restart_and_pod_reuse_create_distinct_physical_samples
    binding.lane = BindingLane::Home;
    let home = prepare_physical_identity(&binding, 1, MetricKind::VolumeCapacity);
    let wrong_metric = prepare_physical_identity(&binding, 1, MetricKind::Memory);
    assert(home matches Ok(PhysicalPlan::Home { volume_uid }) && volume_uid@ == "volume"@);
    assert(wrong_metric matches Err(EvidenceError::Attribution));
}

fn attaches_only_the_selected_identity_labels() {
    let identity = PhysicalPlan::Compute { pod_uid: "pod-1", container_id: "container-2" };
    let labels = RawLabels {
        cluster: Some("cluster"), namespace: Some("namespace"), pod_uid: Some("pod-1"),
        container_id: Some("container-2"), volume_uid: None,
    };
    let admitted = raw_labels_match(identity, (Some("pod"), "volume"), "cluster", "namespace", "pod", labels);
    let wrong_cluster = raw_labels_match(identity, (Some("pod"), "volume"), "other", "namespace", "pod", labels);
    let wrong_container = raw_labels_match(
        PhysicalPlan::Compute { pod_uid: "pod-1", container_id: "old-container" },
        (Some("pod"), "volume"), "cluster", "namespace", "pod", labels,
    );
    assert(admitted && !wrong_cluster && !wrong_container); // checks labels_rule as sample_custody_labels with sample_custody_client::attaches_only_the_selected_identity_labels in sandbox_metrics::measured_evidence::tests::rejects_missing_uid_and_conflicting_sample_values
}

fn refuses_absent_label_even_when_expected_empty() {
    let missing = label_is(None, "");
    let present = label_is(Some(""), "");
    let different = label_is(Some("pod"), "container");
    assert(!missing && present && !different); // checks label_matches_rule as sample_custody_label with sample_custody_client::refuses_absent_label_even_when_expected_empty in sandbox_metrics::measured_evidence::tests::rejects_missing_uid_and_conflicting_sample_values
}

fn keeps_lineage_for_compute_observations() {
    let original = Lineage { generation: Some(9), sandbox_uid: "native", claim_uid: "claim" };
    let compute = attribution_lineage(MetricKind::Cpu, original);
    let home = attribution_lineage(MetricKind::VolumeUsed, original);
    assert((compute matches Some(value) && value.generation == Some(9) && value.sandbox_uid@ == "native"@ && value.claim_uid@ == "claim"@) && home.is_none()); // checks lineage_rule as sample_custody_lineage with sample_custody_client::keeps_lineage_for_compute_observations in sandbox_metrics::measured_evidence::tests::shared_home_replays_across_generations_but_conflicting_attribution_refuses
}

fn refuses_changed_bits_or_compute_lineage_on_replay() {
    let bits: [u8; 8] = [0, 0, 0, 0, 0, 0, 0, 0];
    let other_bits: [u8; 8] = [128, 0, 0, 0, 0, 0, 0, 0];
    let lineage = Lineage { generation: Some(1), sandbox_uid: "native", claim_uid: "claim" };
    let old = ReplayAttribution {
        id: "sample", value: &bits, owner: "owner", sandbox: "sandbox", lineage: Some(lineage),
    };
    let exact = verify_attribution_replay(&old, &old);
    let other_claim = ReplayAttribution {
        id: "sample", value: &bits, owner: "owner", sandbox: "sandbox",
        lineage: Some(Lineage { generation: Some(1), sandbox_uid: "native", claim_uid: "other" }),
    };
    let different_bits = ReplayAttribution {
        id: "sample", value: &other_bits, owner: "owner", sandbox: "sandbox", lineage: Some(lineage),
    };
    let changed = verify_attribution_replay(&old, &other_claim);
    let signed_zero = verify_attribution_replay(&old, &different_bits);
    assert(exact == Ok(()) && changed == Err(EvidenceError::ConflictingObservation) && signed_zero == Err(EvidenceError::ConflictingObservation)); // checks attribution_replay_rule as sample_custody_replay with sample_custody_client::refuses_changed_bits_or_compute_lineage_on_replay in sandbox_metrics::measured_evidence::tests::split_batches_with_different_value_bits_cannot_disagree_about_replay
}

fn scopes_series_to_exact_metric_and_deployment_labels() {
    let named = SeriesScope { source: "source", metric: MetricKind::Cpu, cluster: "cluster", namespace: "old" };
    let other = SeriesScope { source: "source", metric: MetricKind::Cpu, cluster: "cluster", namespace: "new" };
    let other_metric = SeriesScope { source: "source", metric: MetricKind::Memory, cluster: "cluster", namespace: "old" };
    let same = same_series_scope(&named, &named);
    let renamed = same_series_scope(&named, &other);
    let metric = same_series_scope(&named, &other_metric);
    assert(same && !renamed && !metric); // checks series_scope_rule as sample_custody_scope with sample_custody_client::scopes_series_to_exact_metric_and_deployment_labels in sandbox_metrics::measured_evidence::tests::container_restart_and_pod_reuse_create_distinct_physical_samples
}

fn physical_replay_does_not_cross_container_incarnations() {
    let original = PhysicalPlan::Compute { pod_uid: "pod", container_id: "container" };
    let restarted = PhysicalPlan::Compute { pod_uid: "pod", container_id: "restart" };
    let home = PhysicalPlan::Home { volume_uid: "pod" };
    let same = same_physical_identity(original, original);
    let restart = same_physical_identity(original, restarted);
    let different_kind = same_physical_identity(original, home);
    assert(same && !restart && !different_kind); // checks physical_scope_rule as sample_custody_physical with sample_custody_client::physical_replay_does_not_cross_container_incarnations in sandbox_metrics::measured_evidence::tests::container_restart_and_pod_reuse_create_distinct_physical_samples
}

fn admits_one_complete_day_but_not_an_empty_or_wider_request() {
    let day = checked_capture_bounds(Range { from: 1, to: 86_401 });
    let oversized = checked_capture_bounds(Range { from: 1, to: 86_402 });
    let empty = checked_capture_bounds(Range { from: 1, to: 1 });
    assert(day == Ok(()) && oversized == Err(EvidenceError::InvalidSample) && empty == Err(EvidenceError::InvalidSample)); // checks capture_bounds_rule as sample_custody_capture_bounds with sample_custody_client::admits_one_complete_day_but_not_an_empty_or_wider_request in sandbox_metrics::measured_evidence::tests::split_out_of_order_samples_replay_and_open_bindings_end_at_the_observation
}

fn scales_both_endpoints_before_testing_overflow() {
    let ms = capture_millisecond_bounds(Range { from: 2, to: 7 });
    let overflow = capture_millisecond_bounds(Range { from: 2, to: u64::MAX });
    assert(ms == Ok((2_000, 7_000)) && overflow == Err(EvidenceError::InvalidSample)); // checks milliseconds_rule as sample_custody_milliseconds with sample_custody_client::scales_both_endpoints_before_testing_overflow in sandbox_metrics::measured_evidence::tests::split_out_of_order_samples_replay_and_open_bindings_end_at_the_observation
}

fn binds_the_stored_and_recomputed_id_before_replay() {
    let exact = retained_observation_header(1, "source", "source", "sample", "sample", "sample");
    let forged = retained_observation_header(1, "source", "source", "sample", "sample", "other");
    let stale = retained_observation_header(2, "source", "source", "sample", "sample", "sample");
    assert(exact == Ok(()) && forged == Err(EvidenceError::InvalidSample) && stale == Err(EvidenceError::InvalidSample)); // checks retained_observation_header_rule as sample_custody_header with sample_custody_client::binds_the_stored_and_recomputed_id_before_replay in sandbox_metrics::measured_evidence::tests::retained_payload_checks_both_digests_and_preserves_replay_semantics
}

fn reads_only_the_valid_sample_in_the_half_open_binding() {
    let window = Range { from: 10, to: 20 };
    let inside = retained_sample_scope("digest", "digest", 19_999, window, 0);
    let at_right = retained_sample_scope("digest", "digest", 20_000, window, 0);
    let wrong_digest = retained_sample_scope("other", "digest", 19_999, window, 0);
    let negative = retained_sample_scope("digest", "digest", 19_999, window, 0x8000_0000_0000_0001);
    assert(inside == Ok(()) && at_right == Err(EvidenceError::InvalidSample) && wrong_digest == Err(EvidenceError::InvalidSample) && negative == Err(EvidenceError::InvalidSample)); // checks retained_sample_scope_rule as sample_custody_retained_sample with sample_custody_client::reads_only_the_valid_sample_in_the_half_open_binding in sandbox_metrics::measured_evidence::tests::retained_payload_checks_both_digests_and_preserves_replay_semantics
}

fn excludes_cutoff_before_checking_value_bits() {
    let at_cutoff = capture_sample((10_000, 20_000), 20_000, 0x7ff0_0000_0000_0000);
    let at_start = capture_sample((10_000, 20_000), 10_000, 0x8000_0000_0000_0000);
    let infinite = capture_sample((10_000, 20_000), 10_000, 0x7ff0_0000_0000_0000);
    assert(at_cutoff is Skip && at_start is Insert && infinite is Refuse); // checks capture_sample_rule as sample_custody_capture_sample with sample_custody_client::excludes_cutoff_before_checking_value_bits in sandbox_metrics::measured_evidence::tests::split_out_of_order_samples_replay_and_open_bindings_end_at_the_observation
}

fn refuses_duplicate_timestamp_with_different_bytes() {
    let bits: [u8; 8] = [0, 0, 0, 0, 0, 0, 0, 0];
    let different: [u8; 8] = [128, 0, 0, 0, 0, 0, 0, 0];
    let first = admit_captured_duplicate(None, &bits);
    let replay = admit_captured_duplicate(Some(bits), &bits);
    let conflict = admit_captured_duplicate(Some(bits), &different);
    assert(first == Ok(()) && replay == Ok(()) && conflict == Err(EvidenceError::ConflictingObservation)); // checks captured_duplicate_rule as sample_custody_duplicate with sample_custody_client::refuses_duplicate_timestamp_with_different_bytes in sandbox_metrics::measured_evidence::tests::rejects_missing_uid_and_conflicting_sample_values
}


fn sample_keys_keep_source_cluster_namespace_and_timestamp_in_order() {
    let key = sample_key_fields("source", "cluster", "namespace", 30_001);
    assert(key.0@ == "source"@ && key.1@ == "cluster"@ && key.2@ == "namespace"@ && key.3 == 30_001); // checks sample_key_fields_rule as sample_custody_key with sample_custody_client::sample_keys_keep_source_cluster_namespace_and_timestamp_in_order in sandbox_metrics::measured_evidence::tests::retained_payload_checks_both_digests_and_preserves_replay_semantics
}

}
