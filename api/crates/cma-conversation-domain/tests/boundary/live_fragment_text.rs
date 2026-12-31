use cma_conversation_domain::live_fragment_text::live_fragment_suffix;

#[test]
fn the_unsent_rest_starts_at_a_character() {
    assert_eq!(live_fragment_suffix("éxy", 0), Some("éxy"));
    assert_eq!(live_fragment_suffix("éxy", 1), None);
    assert_eq!(live_fragment_suffix("éxy", 2), Some("xy"));
    assert_eq!(live_fragment_suffix("éxy", 4), Some(""));
    assert_eq!(live_fragment_suffix("éxy", 5), None);
}
