verus! {

use crate::access_config_decision::exact_access_agent_id;
use crate::config_token_order::{token_values, tokens_strictly_ascending};
use vstd::string::StringSliceAdditionalSpecFns;

pub open spec fn access_migration_agents_rule(
    revision: u64, raw: Seq<String>, selected: Option<Vec<&str>>,
) -> bool {
    let valid = 2 <= revision <= i64::MAX as u64 && 1 <= raw.len() <= 64
        && (raw.len() == 1 && raw[0]@ == "*"@
            || forall|i: int| 0 <= i < raw.len() ==>
                exact_access_agent_id(vstd::utf8::encode_utf8((#[trigger] raw[i])@)));
    match selected {
        None => !valid,
        Some(agents) => valid && tokens_strictly_ascending(agents@)
            && token_values(agents@) == raw.map_values(|v: String| vstd::utf8::encode_utf8(v@)).to_set(),
    }
}

pub open spec fn first_origin_values(origins: Seq<String>) -> Seq<Seq<char>>
    decreases origins.len(),
{
    if origins.len() == 0 {
        Seq::empty()
    } else {
        let previous = first_origin_values(origins.drop_last());
        let origin = origins.last()@;
        if previous.contains(origin) { previous } else { previous.push(origin) }
    }
}

pub open spec fn retained_origins_rule(raw: Seq<String>, selected: Option<Vec<&str>>) -> bool {
    let unique = first_origin_values(raw);
    match selected {
        None => unique.len() > 4,
        Some(origins) => unique.len() <= 4 && origins@.map_values(|v: &str| v@) == unique,
    }
}
}
