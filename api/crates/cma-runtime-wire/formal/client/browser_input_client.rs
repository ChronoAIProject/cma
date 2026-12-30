use cma_runtime_wire::browser_control::{
    browser_input_byte_bounds, browser_input_key_allowed, browser_input_text_allowed,
    browser_input_utf16_units, browser_input_valid_rule, BrowserInput,
};
use vstd::utf8::encode_utf8;

verus! {

// Count one unit for every scalar and one extra for every supplementary scalar.
proof fn browser_input_count_by_plane(text: Seq<char>)
    ensures
        browser_input_utf16_units(text)
            == text.len() + text.filter(|scalar: char| scalar >= '\u{10000}').len(),
    decreases text.len()
{
    if text.len() > 0 {
        let tail = text.drop_first();
        browser_input_count_by_plane(tail);
        assert(text =~= seq![text.first()] + tail);
        tail.lemma_filter_prepend(text.first(), |scalar: char| scalar >= '\u{10000}');
    }
}

spec fn browser_input_expected_keys() -> Set<Seq<char>> {
    set![
        "Backspace"@, "Tab"@, "Enter"@, "Escape"@, "Home"@, "End"@,
        "ArrowLeft"@, "ArrowUp"@, "ArrowRight"@, "ArrowDown"@, "Delete"@,
    ]
}

pub fn check_browser_input_valid(input: &BrowserInput) {
    let accepted = input.valid();
    let ghost expected = match input {
        BrowserInput::Click { x, y } => !(*x >= 1280 || *y >= 720),
        BrowserInput::Key { key } => browser_input_expected_keys().contains(key@),
        BrowserInput::Text { text } => {
            let scalars = text@;
            let bytes = encode_utf8(scalars).len();
            let extra = scalars.filter(|scalar: char| scalar >= '\u{10000}').len();
            bytes != 0 && bytes < 4097 && scalars.len() + extra < 1025
        },
    };
    proof {
        if let BrowserInput::Text { text } = input {
            browser_input_count_by_plane(text@);
        }
    }
    assert(accepted == expected); // checks browser_input_valid_rule with check_browser_input_valid in browser_input::browser_input_agrees_at_both_public_boundaries
}

proof fn browser_input_click_and_key_literals() {
    assert(browser_input_valid_rule(&BrowserInput::Click { x: 0, y: 0 }));
    assert(browser_input_valid_rule(&BrowserInput::Click { x: 1279, y: 719 }));
    assert(!browser_input_valid_rule(&BrowserInput::Click { x: 1280, y: 719 }));
    assert(!browser_input_valid_rule(&BrowserInput::Click { x: 1279, y: 720 }));

    reveal_strlit("");
    reveal_strlit("delete");
    reveal_strlit("ArrowDown");
    reveal_strlit("ArrowLeft");
    reveal_strlit("ArrowRight");
    reveal_strlit("ArrowUp");
    reveal_strlit("Backspace");
    reveal_strlit("Delete");
    reveal_strlit("End");
    reveal_strlit("Enter");
    reveal_strlit("Escape");
    reveal_strlit("Home");
    reveal_strlit("Tab");
    assert(browser_input_key_allowed("ArrowDown"@));
    assert(browser_input_key_allowed("Backspace"@));
    assert(browser_input_key_allowed("Delete"@));
    assert(!browser_input_key_allowed(""@));
    assert(!browser_input_key_allowed("delete"@));
}

proof fn browser_input_ascii_lengths(n: nat)
    ensures
        encode_utf8(Seq::new(n, |_: int| 'a')).len() == n,
        browser_input_utf16_units(Seq::new(n, |_: int| 'a')) == n,
    decreases n
{
    let text = Seq::new(n, |_: int| 'a');
    if n > 0 {
        let previous = Seq::new((n - 1) as nat, |_: int| 'a');
        browser_input_ascii_lengths((n - 1) as nat);
        assert(text.drop_first() =~= previous);
        assert(text =~= previous.push('a'));
        vstd::utf8::encode_utf8_push(previous, 'a');
        assert(encode_utf8(seq!['a']).len() == 1) by (compute);
    }
}

proof fn browser_input_text_literals() {
    assert(!browser_input_byte_bounds(0));
    assert(browser_input_byte_bounds(1));
    assert(browser_input_byte_bounds(4096));
    assert(!browser_input_byte_bounds(4097));
    assert(!browser_input_text_allowed(Seq::empty())) by (compute);

    browser_input_ascii_lengths(1024);
    browser_input_ascii_lengths(1025);
    assert(browser_input_text_allowed(Seq::new(1024, |_: int| 'a')));
    assert(!browser_input_text_allowed(Seq::new(1025, |_: int| 'a')));
    assert(browser_input_utf16_units(seq!['\0', '\u{ffff}', '\u{10000}', '\u{10ffff}']) == 6)
        by (compute);
}

}
