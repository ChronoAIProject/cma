use std::collections::BTreeMap;

use cma_runtime_policy::RuntimeSwitchKey;
use serde::Deserialize;

#[derive(Deserialize)]
struct Shard {
    entries: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    key: String,
    service: String,
    default: DefaultValue,
    runtime_policy: Policy,
}

#[derive(Deserialize)]
struct DefaultValue {
    literal: bool,
}

#[derive(Deserialize)]
struct Policy {
    service_owner: String,
    failure_policy: String,
}

#[test]
fn checked_in_runtime_catalog_matches_consumer_policy() {
    let shard: Shard = serde_json::from_str(include_str!(
        "../../../../config/switch-registry/entries/runtime-policy.json"
    ))
    .expect("checked-in runtime switch catalog");
    let mut catalog = BTreeMap::new();
    for entry in shard.entries {
        assert!(catalog.insert(entry.key.clone(), entry).is_none());
    }
    for key in RuntimeSwitchKey::ALL {
        let spec = key.spec();
        let entry = catalog
            .remove(spec.name)
            .expect("runtime switch catalogued");
        assert_eq!(entry.default.literal, spec.default, "{}", spec.name);
        let owner = serde_json::to_value(spec.owner).unwrap();
        let failure = serde_json::to_value(spec.failure).unwrap();
        assert_eq!(owner, entry.service, "{}", spec.name);
        assert_eq!(owner, entry.runtime_policy.service_owner, "{}", spec.name);
        assert_eq!(
            failure, entry.runtime_policy.failure_policy,
            "{}",
            spec.name
        );
    }
    assert!(catalog.is_empty(), "obsolete runtime switches in catalog");
}
