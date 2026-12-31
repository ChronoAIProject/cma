use cma_conversation_domain::semantic_output::{append_bounded, bounded_prefix, bounded_ref};

#[test]
fn bounded_text_keeps_utf8_boundaries() {
    assert_eq!(bounded_prefix("Ax", 1), "A");
    assert_eq!(bounded_prefix("Ax", 0), "");
    assert_eq!(bounded_prefix("Ax", 9), "Ax");
    assert_eq!(bounded_prefix("éabc", 1), "");
    assert_eq!(bounded_prefix("éabc", 2), "é");
    assert_eq!(bounded_ref("Ax", 1), "A");
    assert_eq!(bounded_ref("éabc", 1), "");
    let mut text = "a".to_owned();
    append_bounded(&mut text, "éxyz", 3);
    assert_eq!(text, "aé");
    append_bounded(&mut text, "z", 3);
    assert_eq!(text, "aé");
    append_bounded(&mut text, "é", 4);
    assert_eq!(text, "aé");
}
