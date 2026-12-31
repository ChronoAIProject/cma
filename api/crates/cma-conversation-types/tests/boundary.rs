use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;
use std::fmt::Debug;

mod boundary {
    mod admission;
    mod events;
    mod independent;
    mod interaction;
    mod orders;
    mod records;
    mod scopes;
    mod vocabulary;
}

fn cloned<T: Clone>(value: &T) -> T {
    value.clone()
}

fn copied<T: Copy>(value: &T) -> T {
    *value
}

fn wire<T: Serialize + DeserializeOwned + Debug + Clone + Eq>(value: T, json: &str, debug: &str) {
    let decoded: T = serde_json::from_str(json).unwrap();
    assert_eq!(decoded, value);
    assert_eq!(format!("{value:?}"), debug);
    assert_eq!(serde_json::to_string(&value).unwrap(), json);
    let copy = cloned(&decoded);
    assert_eq!(copy, value);
    assert_eq!(format!("{copy:?}"), debug);
    assert_eq!(serde_json::to_string(&copy).unwrap(), json);
}

fn rejects<T: DeserializeOwned>(json: &str) {
    assert!(serde_json::from_str::<T>(json).is_err(), "accepted {json}");
}

fn spellings(name: &str) -> Vec<String> {
    let mut camel = String::new();
    for (i, word) in name.split('_').enumerate() {
        if i == 0 {
            camel.push_str(word);
        } else {
            camel.push_str(&word[..1].to_uppercase());
            camel.push_str(&word[1..]);
        }
    }
    vec![
        name.to_uppercase(),
        format!(" {name}"),
        format!("{name} "),
        camel,
        name.replace('_', "-"),
        name.replace('_', ""),
    ]
}

// The path is a JSON pointer to the record under test, possibly inside an
// AgentContent variant. Each alternative changes just one field of the fixture.
fn fields<T: DeserializeOwned + Debug + Eq>(
    json: &str,
    path: &str,
    alternatives: &[(&str, Value)],
    optional: &[&str],
) {
    let original: T = serde_json::from_str(json).unwrap();
    let input: Value = serde_json::from_str(json).unwrap();
    let mut extra = input.clone();
    extra.pointer_mut(path).unwrap()["extra"] = Value::Bool(true);
    rejects::<T>(&extra.to_string());

    for (name, alternative) in alternatives {
        let mut changed = input.clone();
        let record = changed.pointer_mut(path).unwrap().as_object_mut().unwrap();
        let old = record.insert((*name).into(), alternative.clone()).unwrap();
        assert_ne!(old, *alternative);
        let parsed = serde_json::from_value::<T>(changed).unwrap();
        assert_ne!(original, parsed, "{path}/{name}");
        assert_ne!(parsed, original, "{path}/{name}");

        let mut missing = input.clone();
        let record = missing.pointer_mut(path).unwrap().as_object_mut().unwrap();
        record.remove(*name).unwrap();
        if !optional.contains(name) {
            rejects::<T>(&missing.to_string());
            missing.pointer_mut(path).unwrap()[name] = Value::Null;
            if *name != "payload" {
                rejects::<T>(&missing.to_string());
            }
        }
        for wrong in spellings(name) {
            if wrong != *name {
                let mut renamed = input.clone();
                let record = renamed.pointer_mut(path).unwrap().as_object_mut().unwrap();
                record.remove(*name).unwrap();
                record.insert(wrong, old.clone());
                rejects::<T>(&renamed.to_string());
            }
        }

        // A Value would already have discarded the duplicate.
        let key = format!(r#""{name}":"#);
        let duplicate = format!("{key}{alternative},{key}");
        rejects::<T>(&json.replacen(&key, &duplicate, 1));
    }
}

fn wrong_labels<T: DeserializeOwned>(json: &str, tag: &str, label: &str, aliases: &[&str]) {
    let mut input: Value = serde_json::from_str(json).unwrap();
    input.as_object_mut().unwrap().remove(tag).unwrap();
    rejects::<T>(&input.to_string());
    for bad in [Value::Null, Value::Bool(false), Value::from(0)] {
        input[tag] = bad;
        rejects::<T>(&input.to_string());
    }
    let key = format!(r#""{tag}":"#);
    let duplicate = format!(r#"{key}"{label}",{key}"#);
    rejects::<T>(&json.replacen(&key, &duplicate, 1));
    for wrong in spellings(tag) {
        if wrong != tag {
            input.as_object_mut().unwrap().remove(tag);
            input[&wrong] = Value::String(label.into());
            rejects::<T>(&input.to_string());
            input.as_object_mut().unwrap().remove(&wrong);
        }
    }
    for wrong in spellings(label)
        .iter()
        .map(String::as_str)
        .chain(aliases.iter().copied())
    {
        if wrong != label {
            input[tag] = Value::String(wrong.into());
            rejects::<T>(&input.to_string());
        }
    }
}
