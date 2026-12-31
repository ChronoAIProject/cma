#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("key_spec.rs");

/// Append a fixed-width decimal sequence after the original string.
#[cfg_attr(verus_keep_ghost, verus_spec(
    requires width <= 20, (value as int) < decimal_width_limit(width as nat),
    ensures agent_log_decimal_append_rule(old(text)@, final(text)@, value, width),
    decreases width,
))]
pub(crate) fn append_decimal(text: &mut String, value: u64, width: u8) {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost prefix = text@;
    }
    if width == 0 {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(text@ =~= prefix + decimal_representation(value, 0));
            assert(text@.skip(prefix.len() as int) =~= Seq::<char>::empty());
        }
        return;
    }

    let quotient = value / 10;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(decimal_width_limit(width as nat) == 10 * decimal_width_limit((width - 1) as nat));
        assert((quotient as int) < decimal_width_limit((width - 1) as nat));
    }
    append_decimal(text, quotient, width - 1);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost leading = text@.skip(prefix.len() as int);
    }
    let digit = (b'0' + (value % 10) as u8) as char;
    text.push(digit);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(text@.len() == prefix.len() + width as nat);
        assert(text@.skip(prefix.len() as int) =~= leading.push(digit));
        assert(decimal_representation(value, width as nat)
            =~= decimal_representation(quotient, (width - 1) as nat).push(digit));
        assert(text@ =~= prefix + decimal_representation(value, width as nat));
        assert(leading.push(digit).drop_last() =~= leading);
        assert(leading.push(digit).last() == digit);
        assert(decimal_value(leading.push(digit)) == value as int);
    }
}

/// Keep the Agent ID and a colon followed by its twenty-digit log position.
#[cfg_attr(verus_keep_ghost, verus_spec(key =>
    ensures agent_log_key_rule(agent@, sequence, key@),
))]
pub fn agent_log_key(agent: &str, sequence: u64) -> String {
    let mut key = agent.to_owned();
    key.push(':');
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(decimal_width_limit(20) == 100_000_000_000_000_000_000int) by (compute);
    }
    append_decimal(&mut key, sequence, 20);
    key
}

/// Match every indexed BSON value against the identity of the decoded row.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures agent_log_mirror_rule(agent, sequence, key, owner, position, result),
))]
pub fn header_matches(
    agent: &str,
    sequence: i64,
    key: Option<&str>,
    owner: Option<&str>,
    position: Option<i64>,
) -> bool {
    if sequence < 0 {
        return false;
    }
    let expected = agent_log_key(agent, sequence as u64);
    match (key, owner) {
        (Some(key), Some(owner)) => {
            key == expected.as_str() && owner == agent && position == Some(sequence)
        }
        _ => false,
    }
}
