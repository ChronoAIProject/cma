//! Shared CMA/NyxID cases. Run the named CMA consumers against their real entry points.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, fs, path::PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/billing_golden_1210")
}

pub(crate) fn bytes(name: &str) -> Vec<u8> {
    assert!(!name.contains('/') && !name.contains('\\'));
    fs::read(root().join(name)).unwrap_or_else(|error| panic!("fixture {name}: {error}"))
}

pub(crate) fn json(name: &str) -> Value {
    serde_json::from_slice(&bytes(name)).unwrap_or_else(|error| panic!("fixture {name}: {error}"))
}

pub(crate) fn cases(consumer: &str, section: &str) -> Vec<Value> {
    json("CASES.json")["cases"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|case| {
            case["contract_section"].as_str().unwrap().split('.').next() == Some(section)
                && case["consumers"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|name| name == consumer)
        })
        .cloned()
        .collect()
}

pub(crate) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[test]
fn shared_corpus_pins_every_byte() {
    let manifest = bytes("SHA256SUMS");
    assert_eq!(
        digest(&manifest),
        "90baf58c689f57aa915b850100f1126fc615697ea07d94fa3d3bbc05bb454385"
    );
    let expected: BTreeSet<_> = std::str::from_utf8(&manifest)
        .unwrap()
        .lines()
        .map(|line| {
            let (hash, name) = line.split_once("  ").unwrap();
            assert_eq!(digest(&bytes(name)), hash, "{name}");
            name.to_owned()
        })
        .collect();
    let actual = fs::read_dir(root())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name != "SHA256SUMS")
        .collect();
    assert_eq!(expected, actual);
    assert_eq!(expected.len(), 337);
}
