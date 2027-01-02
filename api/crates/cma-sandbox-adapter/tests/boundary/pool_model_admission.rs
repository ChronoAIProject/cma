use cma_runtime_wire::home_volume::{HomeVolumeMode, HomeVolumePolicy};
use cma_sandbox_adapter::pool_model_admission::*;

const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn home(mode: HomeVolumeMode) -> HomeVolumePolicy {
    HomeVolumePolicy {
        mode,
        capacity_gib: 20,
        storage_class: "storage".into(),
        template_name: "template".into(),
        template_generation: "generation".into(),
    }
}

#[test]
fn image_admission_preserves_exact_labels_and_refusal_order() {
    use HomeVolumeMode::*;
    assert!(pool_model_label_matches(Some("4"), "4"));
    for label in [None, Some("04"), Some("3"), Some("4 ")] {
        assert!(!pool_model_label_matches(label, "4"));
    }
    assert_eq!(
        recorded_pool_admission(Some("3"), Some("1")),
        RecordedPoolAdmission::Accept
    );
    assert_eq!(
        recorded_pool_admission(Some("3"), Some("2")),
        RecordedPoolAdmission::Refuse
    );
    assert_eq!(
        recorded_pool_admission(None, Some("1")),
        RecordedPoolAdmission::CheckCurrent
    );
    assert_eq!(
        recorded_pool_admission(Some("4"), Some("1")),
        RecordedPoolAdmission::CheckCurrent
    );
    assert_eq!(
        pool_home_admission(true, NativeVctEmptyV1, None, "2"),
        PoolHomeAdmission::CanaryNeedsFullHome
    );
    assert_eq!(
        pool_home_admission(false, NativeVctFullHomeV2, None, "2"),
        PoolHomeAdmission::MissingFullHomeLabel
    );
    assert_eq!(
        pool_home_admission(false, LegacySnapshot, None, "2"),
        PoolHomeAdmission::Accepted
    );
    assert_eq!(
        pool_home_admission(true, NativeVctFullHomeV2, Some("2"), "2"),
        PoolHomeAdmission::Accepted
    );

    assert_eq!(
        pool_encoding_admission(Err("serde")),
        PoolEncodingAdmission::Unencodable
    );
    assert_eq!(
        pool_encoding_admission::<()>(Ok(65536)),
        PoolEncodingAdmission::Accepted
    );
    assert_eq!(
        pool_encoding_admission::<()>(Ok(65537)),
        PoolEncodingAdmission::Oversized
    );
    assert!(!pool_model_uri_has_whitespace("registry/image"));
    assert!(pool_model_uri_has_whitespace("registry/imag e"));

    let home = home(LegacySnapshot);
    let pinned = format!("registry/image@sha256:{DIGEST}");
    let check = |uri: &str, cpu, memory, home| {
        pool_image_admission(uri, uri.rsplit_once("@sha256:"), cpu, memory, home)
    };
    assert_eq!(check("unpinned", 0, 0, &home), PoolImageAdmission::Unpinned);
    assert_eq!(
        check(&pinned, 1, 1_048_576, &home),
        PoolImageAdmission::Accepted
    );
    assert_eq!(check(&pinned, 0, 1, &home), PoolImageAdmission::InvalidSpec);
    assert_eq!(
        check(&pinned, 1, 1_048_577, &home),
        PoolImageAdmission::InvalidSpec
    );
    assert_eq!(
        check(&format!("registry/im age@sha256:{DIGEST}"), 1, 1, &home),
        PoolImageAdmission::InvalidSpec
    );
    assert_eq!(
        check(
            &format!("registry/image@sha256:{}", DIGEST.to_uppercase()),
            1,
            1,
            &home
        ),
        PoolImageAdmission::InvalidSpec
    );
}

#[test]
fn claim_admission_checks_complete_home_and_all_identities() {
    let original = home(HomeVolumeMode::NativeVctFullHomeV2);
    let labels = ["pool", "pool-uid", "template", "template-uid"];
    let secrets = vec!["one".into(), "two".into()];
    let fields = PoolClaimAdmission {
        generation: 7,
        request_home: &original,
        template_home: &original,
        config_digest: DIGEST,
        service_account: "service-account",
        runtime_class: Some("runtime"),
        pull_secrets: &secrets,
        resource_labels: &labels,
    };
    assert!(pool_home_policy_matches(&original, &original));
    assert!(pool_claim_admission_allowed(fields));
    for changed in [
        HomeVolumePolicy {
            mode: HomeVolumeMode::NativeVctEmptyV1,
            ..original.clone()
        },
        HomeVolumePolicy {
            capacity_gib: 21,
            ..original.clone()
        },
        HomeVolumePolicy {
            storage_class: "different".into(),
            ..original.clone()
        },
        HomeVolumePolicy {
            template_name: "different".into(),
            ..original.clone()
        },
        HomeVolumePolicy {
            template_generation: "different".into(),
            ..original.clone()
        },
    ] {
        assert!(!pool_home_policy_matches(&original, &changed));
        assert!(!pool_claim_admission_allowed(PoolClaimAdmission {
            request_home: &changed,
            ..fields
        }));
    }
    let late_bad_secret = vec!["good".into(), "Bad".into()];
    for rejected in [
        PoolClaimAdmission {
            generation: 0,
            ..fields
        },
        PoolClaimAdmission {
            config_digest: "bad",
            ..fields
        },
        PoolClaimAdmission {
            service_account: "Bad",
            ..fields
        },
        PoolClaimAdmission {
            runtime_class: Some("Bad"),
            ..fields
        },
        PoolClaimAdmission {
            pull_secrets: &late_bad_secret,
            ..fields
        },
        PoolClaimAdmission {
            resource_labels: &labels[..3],
            ..fields
        },
        PoolClaimAdmission {
            resource_labels: &["pool", "pool-uid", "template", "Bad"],
            ..fields
        },
    ] {
        assert!(!pool_claim_admission_allowed(rejected));
    }
}
