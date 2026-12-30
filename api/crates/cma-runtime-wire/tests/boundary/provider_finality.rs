use cma_runtime_wire::provider_finality::{digest, identifier};

#[test]
fn identifier_keeps_utf8_byte_limit_trim_and_controls() {
    let check: fn(&str) -> bool = identifier;
    for (value, expected) in [
        ("", false),
        ("a", true),
        (" ", false),
        (" a", false),
        ("a ", false),
        ("a b", true),
        ("A:/_9", true),
        ("é", true),
        ("e\u{301}", true),
        ("😀", true),
        ("\u{200b}x\u{feff}", true),
        ("\u{180e}", true),
        ("~", true),
        ("x\u{a0}y", true),
        ("x\u{3000}y", true),
        ("x\u{2028}y", true),
        ("x\u{2029}y", true),
    ] {
        assert_eq!(check(value), expected, "{value:?}");
    }

    for (value, expected) in [
        ("x".repeat(511), true),
        ("x".repeat(512), true),
        ("x".repeat(513), false),
        ("é".repeat(256), true),
        ("é".repeat(256) + "x", false),
        ("界".repeat(170) + "é", true),
        ("界".repeat(171), false),
        ("😀".repeat(128), true),
        ("😀".repeat(128) + "x", false),
    ] {
        assert_eq!(check(&value), expected, "{} bytes", value.len());
    }

    for control in ('\0'..='\u{1f}').chain('\u{7f}'..='\u{9f}') {
        assert!(!check(&control.to_string()), "{control:?}");
        assert!(!check(&format!("{control}x")), "{control:?}");
        assert!(!check(&format!("x{control}y")), "{control:?}");
        assert!(!check(&format!("x{control}")), "{control:?}");
    }

    for space in [
        ' ', '\u{a0}', '\u{1680}', '\u{2000}', '\u{2001}', '\u{2002}', '\u{2003}', '\u{2004}',
        '\u{2005}', '\u{2006}', '\u{2007}', '\u{2008}', '\u{2009}', '\u{200a}', '\u{2028}',
        '\u{2029}', '\u{202f}', '\u{205f}', '\u{3000}',
    ] {
        assert!(!check(&space.to_string()), "{space:?}");
        assert!(!check(&format!("{space}x")), "{space:?}");
        assert!(!check(&format!("x{space}")), "{space:?}");
        assert!(check(&format!("x{space}y")), "{space:?}");
    }
}

#[test]
fn digest_keeps_exact_width_and_lowercase_alphabet() {
    let check: fn(&str) -> bool = digest;
    assert!(!check(""));
    assert!(!check(&"0".repeat(63)));
    assert!(check(&"0".repeat(64)));
    assert!(!check(&"0".repeat(65)));
    assert!(check(&"0123456789abcdef".repeat(4)));
    assert!(!check(&("a".repeat(62) + "é")));
    assert!(!check(&("a".repeat(60) + "😀")));
    assert!(!check(&("a".repeat(63) + "é")));
    assert!(!check(&(" ".to_owned() + &"a".repeat(64))));
    assert!(!check(&("a".repeat(64) + " ")));

    for byte in 0..=127u8 {
        let character = char::from(byte);
        let expected = "0123456789abcdef".contains(character);
        for position in [0, 32, 63] {
            let mut value = "a".repeat(64);
            value.replace_range(position..=position, &character.to_string());
            assert_eq!(check(&value), expected, "{character:?} at {position}");
        }
    }
}
