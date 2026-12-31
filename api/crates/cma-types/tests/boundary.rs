use serde::{de::DeserializeOwned, Serialize};
use std::fmt::Debug;
use std::hash::{DefaultHasher, Hash, Hasher};

// Keep the Rust spelling independent of the wire name and declaration order.
macro_rules! names {
    ($ty:ident; $($variant:ident => $label:literal),+ $(,)?) => {{
        $(
            assert_eq!(format!("{:?}", $ty::$variant), stringify!($variant));
        )+
        [$(($ty::$variant, $label)),+]
    }};
}

mod checks {
    pub mod access;
    pub mod activity;
    pub mod basics;
    pub mod contracts;
    pub mod details;
    pub mod id_validation;
    pub mod operations;
    pub mod pressure;
    pub mod records;
    pub mod refusal_messages;
    pub mod transitions;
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
    rejects::<T>(&["null", "{", "false", &format!("{expected} 0")]);
}

fn strict<T: Serialize + DeserializeOwned + Eq + Clone + Debug>(value: &T, expected: &str) {
    wire(value, expected);
    rejects::<T>(&["{}", &expected.replacen('{', r#"{"extra":true,"#, 1)]);
}

fn labels<T: Serialize + DeserializeOwned + Eq + Copy + Debug>(pairs: &[(T, &str)]) {
    use serde::de::value::{Error, U32Deserializer};
    for (i, (value, label)) in pairs.iter().enumerate() {
        let number = U32Deserializer::<Error>::new(i as u32);
        assert_eq!(T::deserialize(number).unwrap(), *value);
        assert_eq!(cloned(value), *value);
        for (j, (other, _)) in pairs.iter().enumerate() {
            assert_eq!(value == other, i == j);
        }
        rejects::<T>(&[
            &format!(r#"" {} ""#, label),
            &format!(r#""{}""#, label.to_uppercase()),
        ]);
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
    assert!(T::deserialize(U32Deserializer::<Error>::new(pairs.len() as u32)).is_err());
    rejects::<T>(&[r#""unrecognized""#, r#""""#, "[]", "{}"]);
}

fn uuid4(text: &str, prefix: &str) {
    let suffix = text.strip_prefix(prefix).unwrap();
    let id = uuid::Uuid::parse_str(suffix).unwrap();
    assert_eq!(id.get_version_num(), 4);
    assert_eq!(id.get_variant(), uuid::Variant::RFC4122);
    assert_eq!(suffix, id.simple().to_string());
}

fn error<E: std::error::Error + Clone + Eq>(e: E, message: &str, debug: &str) {
    assert_eq!(format!("{e:?}"), debug);
    assert_eq!(e.to_string(), message);
    assert_eq!(e.clone(), e);
    assert!(e.source().is_none());
}

fn cloned<T: Clone>(value: &T) -> T {
    value.clone()
}

// Rebuild the fixtures so equality must work across independent allocations.
fn distinct<T: Eq + Debug, const N: usize>(make: impl Fn() -> [T; N]) {
    let first = make();
    let second = make();
    for (i, a) in first.iter().enumerate() {
        for (j, b) in second.iter().enumerate() {
            assert_eq!(a == b, i == j, "{a:?} vs {b:?}");
        }
    }
}

fn ordered<T: Ord + Copy + Debug>(pairs: &[(T, &str)]) {
    for (i, (a, _)) in pairs.iter().enumerate() {
        assert_eq!(cloned(a), *a);
        for (j, (b, _)) in pairs.iter().enumerate() {
            assert_eq!(a == b, i == j);
            assert_eq!(a.cmp(b), i.cmp(&j));
            assert_eq!(a.partial_cmp(b), Some(i.cmp(&j)));
        }
    }
}

fn discriminants<T: Hash>(pairs: &[(T, &str)]) {
    for (i, (variant, _)) in pairs.iter().enumerate() {
        assert_eq!(hash(variant), hash(i as isize));
    }
}
