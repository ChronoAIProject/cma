use cma_usage::{allocated_transport_rules::Cursor, nyxid_pagination_rules::*};
use vstd::prelude::*;

verus! {

pub fn a_later_repeat_and_the_ninth_page_are_refused() {
    proof {
        reveal_strlit("earlier");
        reveal_strlit("repeat");
        reveal_strlit("three");
        reveal_strlit("four");
        reveal_strlit("five");
        reveal_strlit("six");
        reveal_strlit("seven");
        reveal_strlit("next");
    }
    let mut seen = Vec::new();
    seen.push("earlier".to_string());
    seen.push("repeat".to_string());
    let first_two = seen.as_slice();
    assert(first_two@[1]@ == "repeat"@);
    let repeated = nyxid_continuation(first_two, "repeat");
    assert(!repeated) by {
        if repeated {
            assert forall |i: int| 0 <= i < first_two@.len() implies
                #[trigger] first_two@[i]@ != "repeat"@ by {}
            assert(first_two@[1int]@ != "repeat"@);
        }
    }
    seen.push("three".to_string());
    seen.push("four".to_string());
    seen.push("five".to_string());
    seen.push("six".to_string());
    seen.push("seven".to_string());
    let first_seven = seen.as_slice();
    assert forall |i: int| 0 <= i < first_seven@.len() implies
        #[trigger] first_seven@[i]@ != "next"@ by {
        assert(i == 0 || i == 1 || i == 2 || i == 3 || i == 4 || i == 5 || i == 6);
    }
    let eighth = nyxid_continuation(first_seven, "next");
    seen.push("next".to_string());
    let ninth = nyxid_continuation(seen.as_slice(), "new");
    assert(!repeated && eighth && !ninth); // checks nyxid_continuation_rule as nyxid_continuation with nyxid_pagination_client::a_later_repeat_and_the_ninth_page_are_refused in nyxid_response_boundary::nyxid_pagination_rejects_a_later_repeat_or_a_changed_retained_head
}

pub fn the_validated_digest_must_stay_the_same_on_a_continuation() {
    let first = Cursor {
        stream_id: "stream".to_string(),
        contiguous_sequence: "7".to_string(),
        validated_sequence: "5".to_string(),
        highest_sequence: "12".to_string(),
        head_digest: Some("latest".to_string()),
        validated_head_digest: Some("verified".to_string()),
        missing_ranges: Vec::new(),
    };
    let next = Cursor {
        stream_id: "stream".to_string(),
        contiguous_sequence: "7".to_string(),
        validated_sequence: "5".to_string(),
        highest_sequence: "12".to_string(),
        head_digest: Some("latest".to_string()),
        validated_head_digest: None,
        missing_ranges: Vec::new(),
    };
    let same = nyxid_page_matches(&first, &first);
    let missing = nyxid_page_matches(&first, &next);
    let both_absent = nyxid_page_matches(&next, &next);
    assert(same && !missing && both_absent); // checks nyxid_page_matches_rule as nyxid_page_matches with nyxid_pagination_client::the_validated_digest_must_stay_the_same_on_a_continuation in nyxid_response_boundary::nyxid_pagination_rejects_a_later_repeat_or_a_changed_retained_head
}

}
