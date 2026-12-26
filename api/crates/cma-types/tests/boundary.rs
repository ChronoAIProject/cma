use serde::{de::DeserializeOwned, Serialize};
use std::fmt::Debug;
use std::hash::{DefaultHasher, Hash, Hasher};

mod checks {
    pub mod access;
    pub mod activity;
    pub mod basics;
    pub mod operations;
    pub mod pressure;
}

fn hash(value: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}

fn rejects<T: DeserializeOwned>(inputs: &[&str]) {
    for input in inputs {
        assert!(
            serde_json::from_str::<T>(input).is_err(),
            "accepted {input}"
        );
    }
}

fn wire<T: Serialize + DeserializeOwned + Eq + Clone + Debug>(value: &T, expected: &str) {
    assert_eq!(serde_json::to_string(value).unwrap(), expected);
    assert_eq!(serde_json::from_str::<T>(expected).unwrap(), value.clone());
    assert!(!format!("{value:?}").is_empty());
    rejects::<T>(&["null", "{", "false", &format!("{expected} 0")]);
}

fn strict<T: Serialize + DeserializeOwned + Eq + Clone + Debug>(value: &T, expected: &str) {
    wire(value, expected);
    rejects::<T>(&["{}", &expected.replacen('{', r#"{"extra":true,"#, 1)]);
}

fn labels<T: Serialize + DeserializeOwned + Eq + Copy + Debug>(pairs: &[(T, &str)]) {
    for (value, label) in pairs {
        wire(value, &format!("\"{label}\""));
        assert_eq!(
            serde_json::from_str::<T>(&format!(r#"{{"{label}":null}}"#)).unwrap(),
            *value
        );
        rejects::<T>(&[
            &format!(r#"{{"{label}":1}}"#),
            &format!(r#"{{"{label}":null,"extra":1}}"#),
        ]);
    }
    rejects::<T>(&[r#""unrecognized""#, r#""""#, "[]", "{}"]);
}

fn uuid4(text: &str, prefix: &str) {
    let suffix = text.strip_prefix(prefix).unwrap();
    let id = uuid::Uuid::parse_str(suffix).unwrap();
    assert_eq!(id.get_version_num(), 4);
    assert_eq!(id.get_variant(), uuid::Variant::RFC4122);
    assert_eq!(suffix, id.simple().to_string());
}

fn error<E: std::error::Error + Clone + Eq>(e: E, message: &str) {
    assert_eq!(e.to_string(), message);
    assert_eq!(e.clone(), e);
    assert!(!format!("{e:?}").is_empty());
    assert!(e.source().is_none());
}
