pub use status_fields::*;

use vstd::utf8::encode_utf8;

verus! {

pub open spec fn browser_input_byte_bounds(bytes: nat) -> bool {
    1 <= bytes <= 4096
}

pub open spec fn browser_input_utf16_units(scalars: Seq<char>) -> nat
    decreases scalars.len()
{
    if scalars.len() == 0 {
        0
    } else {
        browser_input_utf16_units(scalars.drop_first())
            + if scalars.first() < '\u{10000}' { 1nat } else { 2nat }
    }
}

spec fn browser_input_counted_prefix(all: Seq<char>, remaining: Seq<char>, units: usize) -> bool {
    let consumed = all.len() - remaining.len();
    0 <= consumed
        && units <= 2 * consumed
        && units + browser_input_utf16_units(remaining) == browser_input_utf16_units(all)
}

pub open spec fn browser_input_key_allowed(key: Seq<char>) -> bool {
    key == "ArrowDown"@ || key == "ArrowLeft"@ || key == "ArrowRight"@ || key == "ArrowUp"@
        || key == "Backspace"@ || key == "Delete"@ || key == "End"@ || key == "Enter"@
        || key == "Escape"@ || key == "Home"@ || key == "Tab"@
}

pub open spec fn browser_input_text_allowed(scalars: Seq<char>) -> bool {
    browser_input_byte_bounds(encode_utf8(scalars).len())
        && browser_input_utf16_units(scalars) < 1025
}

pub open spec fn browser_input_valid_rule(input: &BrowserInput) -> bool {
    match input {
        BrowserInput::Click { x, y } => *x <= 1279 && *y <= 719,
        BrowserInput::Text { text } => browser_input_text_allowed(text@),
        BrowserInput::Key { key } => browser_input_key_allowed(key@),
    }
}

}

verus! {
pub use command_fields::{allowed as command_fields_allowed, valid_identifier as browser_control_identifier};
}
