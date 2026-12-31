use cma_sandbox_domain::capabilities::{RuntimeCapabilities, RuntimeCapability};

#[test]
fn a_request_names_its_first_missing_ability() {
    use RuntimeCapability::*;
    let all = [Conversation, Snapshot, Steer, Interrupt, Usage, Resources];
    for bits in 0..64u8 {
        let offered = RuntimeCapabilities::new(
            all.into_iter()
                .filter(|ability| bits >> (*ability as u8) & 1 == 1),
        );
        let advertised: Vec<_> = offered.iter().collect();
        for ability in all {
            assert_eq!(offered.supports(ability), bits >> (ability as u8) & 1 == 1);
        }
        for first in all {
            for second in all {
                let expected = [first, second]
                    .into_iter()
                    .find(|ability| !offered.supports(*ability));
                assert_eq!(
                    cma_sandbox_domain::capabilities::first_missing(&advertised, &[first, second]),
                    expected,
                );
                assert_eq!(
                    offered.require([first, second]),
                    expected.map_or(Ok(()), Err)
                );
            }
        }
        assert_eq!(offered.require([]), Ok(()));
        assert!(offered.iter().is_sorted());
    }
    let offered = RuntimeCapabilities::new([Conversation]);
    let required = [Conversation, Snapshot]
        .into_iter()
        .chain(std::iter::once_with(|| {
            panic!("read a requirement after the first missing capability")
        }));
    assert_eq!(offered.require(required), Err(Snapshot));
}

#[test]
fn runtime_capabilities_keep_the_original_serde_forms() {
    use serde::de::value::{Error, U32Deserializer};
    use serde::Deserialize;
    use serde_json::{from_value, json, to_value};
    use RuntimeCapability::*;

    let variants = [
        (Conversation, "conversation"),
        (Snapshot, "snapshot"),
        (Steer, "steer"),
        (Interrupt, "interrupt"),
        (Usage, "usage"),
        (Resources, "resources"),
    ];
    for (ordinal, (capability, tag)) in variants.into_iter().enumerate() {
        assert_eq!(to_value(capability).unwrap(), json!(tag));
        assert_eq!(
            from_value::<RuntimeCapability>(json!(tag)).unwrap(),
            capability
        );
        assert_eq!(
            RuntimeCapability::deserialize(U32Deserializer::<Error>::new(ordinal as u32)).unwrap(),
            capability,
        );
    }
    assert!(RuntimeCapability::deserialize(U32Deserializer::<Error>::new(6)).is_err());
    assert!(from_value::<RuntimeCapability>(json!("Conversation")).is_err());
    let offered = RuntimeCapabilities::new([Usage, Conversation]);
    assert_eq!(
        to_value(&offered).unwrap(),
        json!(["conversation", "usage"])
    );
    assert_eq!(
        from_value::<RuntimeCapabilities>(json!(["usage", "conversation", "usage"])).unwrap(),
        offered,
    );
}
