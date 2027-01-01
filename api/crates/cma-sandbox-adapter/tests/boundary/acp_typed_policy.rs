use cma_sandbox_adapter::{hosted_acp_typed::Shape, hosted_acp_typed_policy::*};
use serde_json::Value;

#[test]
fn typed_layout_decisions_match_original_bounds() {
    assert!(typed_shape_allowed(8192,64));
    assert!(!typed_shape_allowed(8193,64));
    assert!(!typed_shape_allowed(1,65));
    assert!(typed_string_allowed(4194304,4194304));
    assert!(!typed_string_allowed(4194305,4194304));
    assert_eq!(typed_layout_add(10,12), Some(22));
    assert_eq!(typed_layout_add(usize::MAX,1), None);
    assert_eq!(typed_layout_mul(10,12), Some(120));
    assert_eq!(typed_layout_mul(usize::MAX,2), None);
    assert_eq!(typed_growth_slots(0,2), Some(0));
    assert_eq!(typed_growth_slots(1,2), Some(4));
    assert_eq!(typed_growth_slots(5,3), Some(15));
    assert_eq!(typed_growth_slots(usize::MAX,3), None);
    assert_eq!(typed_peak(7,3),7);
    assert_eq!(typed_peak(3,7),7);
}

#[test]
fn real_shape_retains_its_node_depth_and_string_limits() {
    let array = Value::Array(vec![Value::Null; 8191]);
    assert_eq!(Shape::inspect(&array).unwrap().nodes,8192);
    assert_eq!(Shape::serialized(&array).unwrap().nodes,8192);
    let excess = Value::Array(vec![Value::Null; 8192]);
    assert!(Shape::inspect(&excess).is_err());
    assert!(Shape::serialized(&excess).is_err());

    let mut nested = Value::Null;
    for _ in 0..64 {
        nested = Value::Array(vec![nested]);
    }
    assert!(Shape::inspect(&nested).is_ok());
    assert!(Shape::serialized(&nested).is_ok());
    nested = Value::Array(vec![nested]);
    assert!(Shape::inspect(&nested).is_err());
    assert!(Shape::serialized(&nested).is_err());

    let text = "é".repeat(2097152);
    assert_eq!(Shape::serialized(&text).unwrap().string_bytes,4194304);
    let excess = text + "a";
    assert!(Shape::serialized(&excess).is_err());
    // The borrowed inspection does not duplicate the separate wire-size check.
    assert_eq!(Shape::inspect(&Value::String(excess)).unwrap().string_bytes,4194305);
}
