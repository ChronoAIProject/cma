use cma_runtime_wire::home_request_equality::RetainedHomeRequest;
use cma_sandbox_domain::retained_runtime_migration::{
    RuntimeMigrationIdentity, SandboxCustomRuntimeOrigin,
};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
struct Provider(u64);

impl RetainedHomeRequest for Provider {
    fn matches_retained_request(&self, other: &Self) -> bool {
        self == other
    }
}

fn retained_identity() -> Value {
    json!({
        "sandbox_id": "sandbox", "owner": "owner", "revision": 7,
        "profile_id": "profile", "profile_revision": 1, "profile_digest": "digest",
        "runtime": null, "effective_image": "image",
        "home": {
            "request": {
                "volume_id": "home", "sandbox_id": "sandbox", "scope": "scope",
                "policy": {
                    "mode": "native_vct_full_home_v2", "storage_class": "sc",
                    "capacity_gib": 30, "template_name": "template", "template_generation": "1"
                }
            },
            "receipt": {
                "volume_id": "home", "request_sha256": "digest", "storage_reference": "storage",
                "storage_generation": "03", "native_authority": {
                    "sandbox_uid": "sandbox-uid", "pvc_uid": "pvc-uid",
                    "claim": {
                        "request": 4, "name": "claim", "uid": "claim-uid",
                        "resource_version": "02", "sandbox_name": "assigned"
                    }
                }
            }
        }
    })
}

fn migration_records(
    mut value: Value,
) -> (RuntimeMigrationIdentity<Provider>, SandboxCustomRuntimeOrigin<Provider>) {
    let identity = serde_json::from_value(value.clone()).unwrap();
    let fields = value.as_object_mut().unwrap();
    fields.remove("revision");
    fields.remove("runtime");
    fields.remove("effective_image");
    fields.insert("profile_image".into(), json!("profile-image"));
    (identity, serde_json::from_value(value).unwrap())
}

#[test]
fn both_migration_records_compare_the_complete_original_home() {
    let original = retained_identity();
    let (identity, origin) = migration_records(original.clone());
    assert!(identity.matches_retained_home(&identity));
    assert!(origin.matches_retained_home(&origin));

    for (path, value) in [
        ("/home/request/policy/capacity_gib", json!(31)),
        ("/home/request/scope", Value::Null),
        ("/home/receipt/storage_generation", json!("3")),
        ("/home/receipt/native_authority/claim/request", json!(5)),
        ("/home/receipt/native_authority", Value::Null),
    ] {
        let mut changed = original.clone();
        *changed.pointer_mut(path).unwrap() = value;
        let (next_identity, next_origin) = migration_records(changed);
        assert!(!identity.matches_retained_home(&next_identity), "{path}");
        assert!(!next_identity.matches_retained_home(&identity), "{path}");
        assert!(!origin.matches_retained_home(&next_origin), "{path}");
        assert!(!next_origin.matches_retained_home(&origin), "{path}");
    }
    let mut legacy = original;
    legacy["home"]["receipt"].as_object_mut().unwrap().remove("native_authority");
    let (legacy_identity, legacy_origin) = migration_records(legacy);
    assert!(legacy_identity.matches_retained_home(&legacy_identity));
    assert!(legacy_origin.matches_retained_home(&legacy_origin));
}
