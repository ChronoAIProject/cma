use cma_gateway::{
    matches_reply_tag, reply_character_boundary, reply_prefix_end, reply_prefix_rule,
    reply_tag_rule,
};
use vstd::prelude::*;

verus! {

pub fn check_reply_tags(item: Option<&str>, part: Option<&str>) {
    let message = matches_reply_tag(item, "message");
    let text = matches_reply_tag(part, "output_text");
    let ghost exact_item = match item {
        Some(name) => name@ == "message"@,
        None => false,
    };
    let ghost exact_part = match part {
        Some(name) => name@ == "output_text"@,
        None => false,
    };
    assert(message == exact_item && text == exact_part); // checks reply_tag_rule with response::check_reply_tags in continuation_uses_only_exact_public_tags_in_fragment_order
}

proof fn reply_tag_literals() {
    reveal_strlit("message");
    reveal_strlit("Message");
    reveal_strlit("output_text");
    reveal_strlit("output_text ");
    assert(reply_tag_rule(Some("message"), "message"));
    assert(!reply_tag_rule(Some("Message"), "message"));
    assert(reply_tag_rule(Some("output_text"), "output_text"));
    assert(!reply_tag_rule(Some("output_text "), "output_text"));
    assert(!reply_tag_rule(None, "message"));
}

pub fn check_reply_prefix(bytes: &[u8]) {
    let size = bytes.len();
    let end = reply_prefix_end(bytes);
    let ghost expected_short = if size == 0 { None } else { Some(size) };
    proof {
        assert(reply_character_boundary(bytes@, size as int));
        if let Some(index) = end {
            if size <= 32_768 && index < size {
                assert(!reply_character_boundary(bytes@, size as int));
            }
        }
    }
    let ghost selected_correctly = if size <= 32_768 {
        end == expected_short
    } else {
        match end {
            Some(index) => index <= 32_768,
            None => false,
        }
    };
    assert(selected_correctly); // checks reply_prefix_rule with response::check_reply_prefix in continuation_caps_joined_text_at_a_utf8_boundary

    if size > 32_768 {
        let byte = bytes[32_768];
        if byte < 128 || byte >= 192 {
            assert(reply_character_boundary(bytes@, 32_768));
            if let Some(index) = end {
                if index < 32_768 {
                    assert(!reply_character_boundary(bytes@, 32_768));
                }
            }
            assert(end == Some(32_768));
        } else {
            assert(!reply_character_boundary(bytes@, 32_768));
            assert(end != Some(32_768));
        }
    }
}

proof fn reply_prefix_literals() {
    let before = Seq::new(32_767, |_: int| b'a');
    let exact = before.push(b'a');
    let over = exact.push(b'b');
    let crossing = before.push(0xc2u8).push(0xa0u8);
    assert(reply_prefix_rule(Seq::<u8>::empty(), None));
    assert(reply_prefix_rule(seq![b'a'], Some(1)));
    assert(!reply_prefix_rule(seq![b'a'], None));
    assert(reply_prefix_rule(exact, Some(32_768)));
    assert(reply_prefix_rule(over, Some(32_768)));
    assert(!reply_prefix_rule(over, Some(32_769)));
    assert(crossing[32_767] == 0xc2 && crossing[32_768] == 0xa0);
    assert(reply_prefix_rule(crossing, Some(32_767)));
    assert(!reply_prefix_rule(crossing, Some(32_768)));
}

}
