use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn decimal_width_limit(width: nat) -> int
    decreases width,
{
    if width == 0 { 1 } else { 10 * decimal_width_limit((width - 1) as nat) }
}

pub open spec fn decimal_value(digits: Seq<char>) -> int
    decreases digits.len(),
{
    if digits.len() == 0 {
        0
    } else {
        10 * decimal_value(digits.drop_last()) + digits.last() as int - '0' as int
    }
}

pub open spec fn exact_decimal(digits: Seq<char>, width: nat, sequence: u64) -> bool {
    &&& digits.len() == width
    &&& forall |i: int| 0 <= i < digits.len() ==> '0' <= #[trigger] digits[i] <= '9'
    &&& decimal_value(digits) == sequence as int
}

pub open spec fn decimal_representation(value: u64, width: nat) -> Seq<char>
    decreases width,
{
    if width == 0 {
        Seq::empty()
    } else {
        decimal_representation(value / 10, (width - 1) as nat)
            .push((b'0' + (value % 10) as u8) as char)
    }
}

pub open spec fn agent_log_decimal_append_rule(
    prefix: Seq<char>, result: Seq<char>, value: u64, width: u8,
) -> bool {
    &&& result == prefix + decimal_representation(value, width as nat)
    &&& result.len() == prefix.len() + width as nat
    &&& exact_decimal(result.skip(prefix.len() as int), width as nat, value)
}

pub open spec fn agent_log_key_rule(agent: Seq<char>, sequence: u64, key: Seq<char>) -> bool {
    agent_log_decimal_append_rule(agent.push(':'), key, sequence, 20)
}

pub open spec fn agent_log_mirror_rule(
    agent: &str, sequence: i64, key: Option<&str>, owner: Option<&str>,
    position: Option<i64>, result: bool,
) -> bool {
    let expected_key = agent@.push(':') + decimal_representation(sequence as u64, 20);
    result == (0 <= sequence && position == Some(sequence)
        && (key matches Some(key) && key@ == expected_key)
        && (owner matches Some(owner) && owner@ == agent@))
}

}
