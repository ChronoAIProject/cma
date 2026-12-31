use std::fmt;
use std::fmt::Formatter;

use cma_sandbox_adapter::runtime_decode::{decode, Error};
use serde::de::{Deserializer, Visitor};
use serde::Deserialize;
use serde_json::{json, Value};

#[test]
fn runtime_decoder_keeps_the_exact_error_mode() {
    let value = json!({"expected": "synthetic value"});
    let incumbent = u64::deserialize(&value).unwrap_err().to_string();
    let legacy = decode::<u64>(&value, false).unwrap_err();
    let bounded = decode::<u64>(&value, true).unwrap_err();
    assert!(matches!(&legacy, Error::Legacy(_)));
    assert_eq!(legacy.to_string(), incumbent);
    assert!(matches!(&bounded, Error::Bounded));
    assert_eq!(
        bounded.to_string(),
        "runtime value does not match the supported schema"
    );

    struct UnexpectedFormat;
    impl fmt::Display for UnexpectedFormat {
        fn fmt(&self, _: &mut Formatter<'_>) -> fmt::Result {
            panic!("bounded diagnostic formatted the caller's value");
        }
    }
    let custom = <Error as serde::de::Error>::custom(UnexpectedFormat);
    assert!(matches!(custom, Error::Bounded));
}

#[derive(Debug, PartialEq)]
enum Numeric {
    Unsigned(u64),
    Signed(i64),
    Float(f64),
}

impl<'de> Deserialize<'de> for Numeric {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Kind;
        impl<'de> Visitor<'de> for Kind {
            type Value = Numeric;

            fn expecting(&self, output: &mut Formatter<'_>) -> fmt::Result {
                output.write_str("a number")
            }

            fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<Numeric, E> {
                Ok(Numeric::Unsigned(value))
            }

            fn visit_i64<E: serde::de::Error>(self, value: i64) -> Result<Numeric, E> {
                Ok(Numeric::Signed(value))
            }

            fn visit_f64<E: serde::de::Error>(self, value: f64) -> Result<Numeric, E> {
                Ok(Numeric::Float(value))
            }
        }
        deserializer.deserialize_any(Kind)
    }
}

#[test]
fn runtime_decoder_preserves_visits_and_payloads() {
    for (value, expected) in [
        (json!(0), Numeric::Unsigned(0)),
        (json!(u64::MAX), Numeric::Unsigned(u64::MAX)),
        (json!(-1), Numeric::Signed(-1)),
        (json!(i64::MIN), Numeric::Signed(i64::MIN)),
        (json!(3.0), Numeric::Float(3.0)),
    ] {
        assert_eq!(decode::<Numeric>(&value, true).unwrap(), expected);
    }

    for value in [
        json!(null),
        json!(true),
        json!("original"),
        json!([true, -3, 3.5, "entry"]),
        json!({"field": ["exact", 1, true], "nested": {"value": null}}),
    ] {
        assert_eq!(decode::<Value>(&value, true).unwrap(), value);
    }

    #[derive(Debug, Deserialize, PartialEq)]
    struct Wrapped(String);
    #[derive(Debug, Deserialize, PartialEq)]
    struct Fixture {
        present: Option<Wrapped>,
        absent: Option<bool>,
    }
    let value = json!({"present": "wrapped", "absent": null, "ignored": ["arbitrary", 5]});
    assert_eq!(
        decode::<Fixture>(&value, true).unwrap(),
        Fixture {
            present: Some(Wrapped("wrapped".into())),
            absent: None
        },
    );
    assert!(decode::<String>(&json!(1), true).is_err());
}

#[test]
fn runtime_decoder_requires_one_external_tag() {
    #[derive(Debug, Deserialize, PartialEq)]
    enum Record {
        Unit,
        Number(u64),
    }

    for (value, expected) in [
        (json!("Unit"), Record::Unit),
        (json!({"Unit": null}), Record::Unit),
        (json!({"Number": 19}), Record::Number(19)),
    ] {
        assert_eq!(decode::<Record>(&value, true).unwrap(), expected);
    }

    for value in [
        json!({}),
        json!({"Number": 19, "Unit": null}),
        json!([]),
        json!(true),
    ] {
        assert!(matches!(
            decode::<Record>(&value, true),
            Err(Error::Bounded)
        ));
    }
}
