use cma_core_store::checkpoint_part_layout::{checkpoint_uses_parts, parse_checkpoint_part_size};
use cma_core_store::checkpoint_storage::{checkpoint_object_key, checkpoint_object_key_base};

#[test]
fn checkpoint_suffix_threshold_is_strict() {
    assert!(!checkpoint_uses_parts(33_554_432));
    assert!(checkpoint_uses_parts(33_554_433));
    assert_eq!(
        checkpoint_object_key("fixture.cma".into(), 33_554_433),
        "fixture.cma.parts-v1-33554433"
    );
}

#[test]
fn checkpoint_part_suffix_requires_canonical_size() {
    assert_eq!(
        parse_checkpoint_part_size(b"33554433", 33_554_433),
        Some(33_554_433)
    );
    for invalid in [
        b"33554432".as_slice(),
        b"33554434",
        b"033554433",
        b"+33554433",
        b"",
    ] {
        assert_eq!(parse_checkpoint_part_size(invalid, 33_554_433), None);
    }
    assert_eq!(
        checkpoint_object_key_base("fixture.parts-v1-old.cma.parts-v1-33554433").unwrap(),
        "fixture.parts-v1-old.cma"
    );
    assert!(checkpoint_object_key_base("fixture.cma.parts-v1-33554432").is_err());
}
