use std::collections::BTreeMap;

use serde_json::Value;

use super::{Corpus, Symbols};

pub(super) async fn run_contracts(isolation: bool) {
    let record = ["CMA_RECORD_PUBLIC_CONTRACT", "CMA_UPDATE_PUBLIC_CONTRACT"]
        .iter()
        .any(|key| std::env::var_os(key).is_some_and(|value| value == "1"));
    assert!(
        !isolation || !record,
        "isolation proof must compare immutable expected results"
    );
    let selected = std::env::var("CMA_PUBLIC_CONTRACT_FILE").ok();
    let mut total = 0;
    for path in super::paths() {
        let file_name = path.file_name().unwrap().to_string_lossy();
        // The Notifications REST integration target replays its own fixture.
        if file_name.starts_with("auth-") || file_name == "notifications.json" {
            continue;
        }
        if selected
            .as_ref()
            .is_some_and(|selected| path.file_name().unwrap() != selected.as_str())
        {
            continue;
        }
        let mut corpus: Corpus = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(corpus.version, 1);
        if isolation && !corpus.cases.iter().any(super::tenant_isolation::included) {
            continue;
        }
        replay_corpus(&mut corpus, record, isolation).await;
        total += corpus.cases.len();
        if record {
            let mut encoded = serde_json::to_string_pretty(&corpus).unwrap();
            encoded.push('\n');
            std::fs::write(path, encoded).unwrap();
        }
    }
    assert!(total > 0, "no public contract cases selected");
    eprintln!("Replayed {total} shared public contract cases against real handlers");
}

pub(super) async fn replay_corpus(corpus: &mut Corpus, record: bool, isolation: bool) {
    let mut canonical: BTreeMap<String, BTreeMap<String, Value>> = BTreeMap::new();
    for case in &corpus.cases {
        for (name, header) in &case.header_captures {
            let value = Value::String(
                case.response
                    .headers
                    .get(header)
                    .expect("declared header capture")
                    .clone(),
            );
            if let Some(previous) = canonical
                .entry(case.scenario.clone())
                .or_default()
                .insert(name.clone(), value.clone())
            {
                assert_eq!(
                    previous, value,
                    "conflicting canonical header capture {name}"
                );
            }
        }
        for (name, pointer) in &case.captures {
            let value = case
                .response
                .body
                .pointer(pointer)
                .unwrap_or_else(|| panic!("{} undeclared canonical capture {pointer}", case.id))
                .clone();
            if let Some(previous) = canonical
                .entry(case.scenario.clone())
                .or_default()
                .insert(name.clone(), value.clone())
            {
                assert_eq!(
                    previous, value,
                    "conflicting canonical declaration for {name}"
                );
            }
        }
    }
    let mut scenarios = BTreeMap::new();
    for case in &mut corpus.cases {
        if !scenarios.contains_key(&case.scenario) {
            let scene = super::scenario(&case.scenario).await;
            let mut symbols = Symbols::default();
            for (name, actual) in &scene.symbols {
                let canonical = canonical
                    .get(&case.scenario)
                    .and_then(|values| values.get(name))
                    .unwrap_or_else(|| panic!("undeclared seeded capture {name}"));
                symbols.seed(name, actual, canonical);
            }
            scenarios.insert(case.scenario.clone(), (scene, symbols));
        }
        let (scenario, symbols) = scenarios.get_mut(&case.scenario).unwrap();
        if isolation && super::tenant_isolation::selected(case) {
            super::tenant_isolation::probe(scenario, symbols, case).await;
        }
        super::replay::run(scenario, symbols, case, record).await;
    }
    for (_, symbols) in scenarios.values() {
        symbols.assert_complete();
    }
}
