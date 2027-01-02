use cma_sandbox_adapter::retained_native_identity::{
    append_claim_metadata, same_retained_cleanup, RetainedCleanup, RetainedCleanupObservation,
};
use cma_sandbox_contract::native_authority::{same_claim_fields, ClaimField::*};
use cma_sandbox_contract::native_pool::NativePoolMember;

#[test]
fn complete_claim_and_cleanup_coordinates() {
    let mut first = vec![Number(3)];
    append_claim_metadata(&mut first, "claim", "uid", "7", Some("member"));
    assert!(same_claim_fields(
        &first,
        &[
            Number(3),
            Text("claim"),
            Text("uid"),
            Text("7"),
            Present,
            Text("member")
        ],
    ));
    let mut unassigned = vec![Number(3)];
    append_claim_metadata(&mut unassigned, "claim", "uid", "7", None);
    assert!(same_claim_fields(
        &unassigned,
        &[Number(3), Text("claim"), Text("uid"), Text("7"), Absent],
    ));
    let members = vec![
        NativePoolMember::new("a".into(), "pod-a".into(), Some("pvc-a".into())),
        NativePoolMember::new("b".into(), "pod-b".into(), None),
    ];
    let prior = RetainedCleanup {
        request: &[Number(3)],
        recorded: Some(&first),
        members: &members,
    };
    assert!(same_retained_cleanup(prior, prior));
    let observation = RetainedCleanupObservation {
        request: vec![Number(3)],
        recorded: Some(vec![
            Number(3),
            Text("claim"),
            Text("uid"),
            Text("7"),
            Present,
            Text("member"),
        ]),
        members: &members,
    };
    let view = observation.as_view();
    assert!(std::ptr::eq(view.members, members.as_slice()));
    assert!(same_claim_fields(view.request, &[Number(3)]));
    assert!(same_claim_fields(
        view.recorded.unwrap(),
        &[
            Number(3),
            Text("claim"),
            Text("uid"),
            Text("7"),
            Present,
            Text("member")
        ],
    ));

    assert!(!same_retained_cleanup(
        prior,
        RetainedCleanup {
            recorded: None,
            ..prior
        }
    ));
    assert!(!same_retained_cleanup(
        prior,
        RetainedCleanup {
            recorded: Some(&unassigned),
            ..prior
        }
    ));
    assert!(!same_retained_cleanup(
        prior,
        RetainedCleanup {
            request: &[Number(4)],
            ..prior
        }
    ));
    assert!(!same_retained_cleanup(
        prior,
        RetainedCleanup {
            members: &members[..1],
            ..prior
        }
    ));
    for changed in [
        vec![members[1].clone(), members[0].clone()],
        vec![
            NativePoolMember::new("a".into(), "pod-a".into(), None),
            members[1].clone(),
        ],
        vec![
            NativePoolMember::new("a".into(), "changed".into(), Some("pvc-a".into())),
            members[1].clone(),
        ],
        vec![
            NativePoolMember::new("different".into(), "pod-a".into(), Some("pvc-a".into())),
            members[1].clone(),
        ],
    ] {
        assert!(!same_retained_cleanup(
            prior,
            RetainedCleanup {
                members: &changed,
                ..prior
            }
        ));
    }
}

#[test]
fn request_fields_preserve_all_tags_and_original_values() {
    use cma_runtime_wire::home_volume::{
        HomeVolumeMode, HomeVolumePolicy, HomeVolumeRequest, HomeVolumeScope,
    };
    use cma_sandbox_adapter::retained_native_request::*;

    let mut fields = Vec::new();
    append_native_request_fields(
        &mut fields,
        NativeRequestHeader {
            runtime_generation: 5,
            name: "pool",
            uid: "pool-uid",
            template_name: "template",
            template_uid: "template-uid",
            config_sha256: "digest",
            cold_canary: true,
            generation: 3,
            uri: "image",
            cpu_millis: 100,
            memory_mib: 200,
        },
    );
    assert!(same_claim_fields(
        &fields,
        &[
            Number(5),
            Text("pool"),
            Text("pool-uid"),
            Text("template"),
            Text("template-uid"),
            Text("digest"),
            Flag(true),
            Number(3),
            Text("image"),
            Number(100),
            Number(200)
        ],
    ));

    fields.clear();
    append_native_field_count(&mut fields, 2);
    append_native_label_pair(&mut fields, "a", "first");
    append_native_label_pair(&mut fields, "b", "");
    append_native_field_presence(&mut fields, false);
    append_native_field_presence(&mut fields, true);
    assert!(same_claim_fields(
        &fields,
        &[
            Count(2),
            Text("a"),
            Text("first"),
            Text("b"),
            Text(""),
            Absent,
            Present
        ],
    ));

    for (mode, tag) in [
        (HomeVolumeMode::LegacySnapshot, 0),
        (HomeVolumeMode::NativeVctEmptyV1, 1),
        (HomeVolumeMode::NativeVctFullHomeV2, 2),
    ] {
        let policy = HomeVolumePolicy {
            mode,
            storage_class: "storage".into(),
            capacity_gib: 21,
            template_name: "data".into(),
            template_generation: "8".into(),
        };
        let mut fields = Vec::new();
        append_native_policy_projection(&mut fields, &policy);
        assert!(same_claim_fields(
            &fields,
            &[
                Number(tag),
                Text("storage"),
                Number(21),
                Text("data"),
                Text("8")
            ],
        ));
    }

    let mut home = HomeVolumeRequest {
        volume_id: "volume".into(),
        sandbox_id: "sandbox".into(),
        policy: HomeVolumePolicy {
            mode: HomeVolumeMode::NativeVctFullHomeV2,
            storage_class: "class".into(),
            capacity_gib: 41,
            template_name: String::new(),
            template_generation: String::new(),
        },
        scope: None,
    };
    {
        let mut home_fields = Vec::new();
        append_native_home_projection(&mut home_fields, &home);
        assert!(same_claim_fields(
            &home_fields,
            &[
                Text("volume"),
                Text("sandbox"),
                Number(2),
                Text("class"),
                Number(41),
                Text(""),
                Text(""),
                Absent
            ]
        ));
    }
    let scope = HomeVolumeScope::from_authority("native", &["fixture"]).unwrap();
    home.scope = Some(scope.clone());
    let mut home_fields = Vec::new();
    append_native_home_projection(&mut home_fields, &home);
    assert!(same_claim_fields(
        &home_fields[7..],
        &[Present, Text(scope.as_str())]
    ));

    let secrets = vec!["first".to_owned(), "second".to_owned()];
    let mut pod = Vec::new();
    append_native_pod_prefix(&mut pod, "account", Some("runtime"), &secrets);
    append_native_fs_group(&mut pod, None);
    append_native_fs_group(&mut pod, Some(()));
    assert!(same_claim_fields(
        &pod,
        &[
            Text("account"),
            Present,
            Text("runtime"),
            Count(2),
            Text("first"),
            Text("second"),
            Absent,
            Present,
            Number(0)
        ]
    ));
    pod.clear();
    append_native_pod_prefix(&mut pod, "account", None, &[]);
    assert!(same_claim_fields(
        &pod,
        &[Text("account"), Absent, Count(0)]
    ));

    let mut ports = Vec::new();
    append_native_port(
        &mut ports,
        Some(85),
        Some(RetainedPort::Number(80)),
        Some("TCP"),
    );
    append_native_port(&mut ports, None, Some(RetainedPort::Name("80")), None);
    assert!(same_claim_fields(
        &ports,
        &[
            Present,
            Signed(85),
            Present,
            Signed(80),
            Present,
            Text("TCP"),
            Absent,
            Present,
            Text("80"),
            Absent
        ]
    ));
}
