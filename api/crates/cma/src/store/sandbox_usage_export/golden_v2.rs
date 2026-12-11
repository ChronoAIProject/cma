use super::{payload::Ids, records::*, records_v2::Version, *};
use crate::billing_golden as golden;
use layer2_core::{
    sandbox::{RuntimeBinding, Sandbox, SandboxHome},
    sandbox_usage::{observe, UsageTotals},
    sandbox_usage_evidence::project,
};
use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt};
use serde_json::{json, Value};

fn decimal(value: &Value) -> u64 {
    value.as_str().unwrap().parse().unwrap()
}

fn at(second: u64) -> String {
    layer2_core::rfc3339_at(std::time::UNIX_EPOCH + std::time::Duration::from_secs(second))
}

fn apply_fixture(parent: &mut Sandbox, input: &Value) {
    parent.status = serde_json::from_value(input["lifecycle_state"].clone()).unwrap();
    let allocation = &input["allocation"];
    let resource = &input["resource"];
    let disk_gib = decimal(&allocation["disk_gib"]) as u32;
    parent.profile.content.cpu_millis = decimal(&allocation["cpu_millis"]) as u32;
    parent.profile.content.memory_mib = decimal(&allocation["memory_mib"]) as u32;
    parent.runtime = resource["runtime_id"].as_str().map(|id| RuntimeBinding {
        runtime_id: id.into(),
        runtime_version: "fixture-image".into(),
        bound_at: parent.updated_at.clone(),
        boot_id: None,
        provision_generation: Some(decimal(&resource["runtime_generation"])),
    });
    parent.lifecycle.home = resource["home_id"].as_str().map(|id| {
        let mut home = SandboxHome::reserve(
            &parent.id,
            HomeVolumePolicy {
                mode: Default::default(),
                storage_class: "fixture-home".into(),
                capacity_gib: disk_gib,
                template_name: "fixture-seed".into(),
                template_generation: "fixture-generation".into(),
            },
        )
        .unwrap();
        home.request.volume_id = id.into();
        home.bind(HomeVolumeReceipt {
            native_authority: None,
            volume_id: id.into(),
            request_sha256: home.request.computed_sha256(),
            storage_reference: "fixture-volume".into(),
            storage_generation: resource["home_generation"].as_str().unwrap().into(),
        })
        .unwrap();
        Box::new(home)
    });
}

#[test]
fn billing_golden_c1_projects_all_producer_transitions() {
    let cases = golden::cases("cma_producer", "C1");
    for case in &cases {
        let step = &case["steps"][0];
        assert_eq!(step["operation"], "project_transition");
        let start = decimal(&step["start_ms"]) / 1000;
        let end = decimal(&step["end_ms"]) / 1000;
        let expected = golden::json(step["expected_output_file"].as_str().unwrap());
        let mut parent =
            crate::store::sandbox_mongo_integration_tests::sandbox("billing-golden-parent");
        parent.created_at = at(start);
        parent.updated_at = parent.created_at.clone();
        apply_fixture(&mut parent, &step["prior"]);
        let prior = parent.status;
        let resource = ResourceSnapshot::from_sandbox(&parent);
        let (previous, _) = observe(None, &parent, 1, &parent.updated_at, false)
            .unwrap()
            .unwrap();
        parent.revision += 1;
        parent.updated_at = at(end);
        apply_fixture(&mut parent, &step["next"]);
        let (_, source) = observe(Some(&previous), &parent, 2, &parent.updated_at, false)
            .unwrap()
            .unwrap();
        let capture = Captured {
            stream_id: "00000000-0000-4000-8000-000000000001".into(),
            source,
            previous_revision: Some(1),
            source_gap: false,
            tracking_started_at: start,
            complete_lifecycle: true,
            resource,
        };
        let stream = Stream {
            id: capture.stream_id.clone(),
            source_epoch: "00000000-0000-4000-8000-000000000003".into(),
            namespace: "fixture-producer".into(),
            owner: parent.owner.to_string(),
            owner_issuer: "https://identity.example".into(),
            sandbox_id: parent.id.to_string(),
            created_at: start,
            tracking_started_at: start,
            capture_start: start,
            first_revision: 1,
            last_revision: 2,
            last_ended_at: end,
            complete_lifecycle: true,
            sequence: 1,
            previous_digest: Some("a".repeat(64)),
            projected_revision: Some(1),
            resource: ResourceSnapshot::from_sandbox(&parent),
        };
        let batch = project(&capture.source, start).unwrap();
        let ids = Ids::for_window(&stream, &capture, 0, &batch.facts);
        let body = payload_v2::usage(
            &stream,
            &capture,
            &batch.facts,
            &ids,
            0,
            end,
            Version::V2(Some(prior)),
        )
        .unwrap();
        let mut facts = body["facts"].as_array().unwrap().clone();
        facts.sort_by_key(|fact| decimal(&fact["start_ms"]));
        for fact in &mut facts {
            let fields = fact.as_object_mut().unwrap();
            fields.remove("coverage");
            fields.remove("evidence_revision");
            fields.remove("fact_id");
        }
        let totals = batch
            .facts
            .iter()
            .fold(UsageTotals::default(), |total, fact| {
                total.checked_add(&fact.quantity).unwrap()
            });
        let allocation = &capture.source.next_allocation;
        assert_eq!(
            json!({
                "closing_facts": facts,
                "post_transition_allocation": {
                    "cpu_millis": allocation.cpu_millis.to_string(),
                    "memory_mib": allocation.memory_mib.to_string(),
                    "disk_gib": allocation.disk_gib.to_string(),
                },
                "totals": {
                    "sandbox_cpu_millis_seconds": totals.cpu_millis_seconds.to_string(),
                    "sandbox_memory_mib_seconds": totals.memory_mib_seconds.to_string(),
                    "sandbox_disk_gib_seconds": totals.disk_gib_seconds.to_string(),
                }
            }),
            expected,
            "{}",
            case["id"]
        );
    }
    assert_eq!(cases.len(), 11);
}
