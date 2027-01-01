use std::collections::BTreeMap;
use cma_runtime_wire::{capabilities::{RuntimeContract, RUNTIME_CONTRACT_LABEL, runtime_contract_label_matches}, runtime_versions::RUNTIME_CONTRACT_VERSION};

#[test]
fn runtime_contract_label_preserves_exact_identity() {
    assert!(!runtime_contract_label_matches(None, RUNTIME_CONTRACT_VERSION));
    assert!(!runtime_contract_label_matches(Some("04"), RUNTIME_CONTRACT_VERSION));
    let missing = RuntimeContract::admit("image", &BTreeMap::new()).unwrap_err();
    assert_eq!(missing.image, "image");
    assert_eq!(missing.expected, RUNTIME_CONTRACT_VERSION);
    assert_eq!(missing.found, None);
    let labels = BTreeMap::from([(RUNTIME_CONTRACT_LABEL.to_string(), RUNTIME_CONTRACT_VERSION.to_string())]);
    let capabilities = RuntimeContract::admit("image", &labels).unwrap().capabilities();
    assert!(capabilities.conversation && capabilities.per_agent_home && capabilities.steer && capabilities.interrupt && capabilities.usage && capabilities.resources);
    assert!(!capabilities.snapshot);
}
