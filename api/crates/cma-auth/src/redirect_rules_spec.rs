use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn safe_redirect_byte(byte: u8) -> bool {
    33 <= byte <= 126 && byte != 35 && byte != 92
}

pub open spec fn redirect_text_rule(bytes: Seq<u8>, result: bool) -> bool {
    result == (bytes.len() <= 4096
        && forall |i: int| 0 <= i < bytes.len() ==> safe_redirect_byte(#[trigger] bytes[i]))
}

pub open spec fn share_return_rule(interactive: bool, has_query: bool, result: bool) -> bool {
    result == (interactive && !has_query)
}

pub open spec fn prefill_scalar_rule(character: char, result: bool) -> bool {
    let scalar = character as u32;
    let control = scalar < 32 || 127 <= scalar <= 159;
    let separators = scalar == 8232 || scalar == 8233;
    let format = scalar == 173 || 1536 <= scalar <= 1541 || scalar == 1564
        || scalar == 1757 || scalar == 1807 || 2192 <= scalar <= 2193
        || scalar == 2274 || scalar == 6158 || 8203 <= scalar <= 8207
        || 8234 <= scalar <= 8238 || 8288 <= scalar <= 8292
        || 8294 <= scalar <= 8303 || scalar == 65279 || 65529 <= scalar <= 65531
        || scalar == 69821 || scalar == 69837 || 78896 <= scalar <= 78911
        || 113824 <= scalar <= 113827 || 119155 <= scalar <= 119162
        || scalar == 917505 || 917536 <= scalar <= 917631;
    result == (control || separators || format || scalar == 92)
}


pub open spec fn opaque_redirect_component(component: &&str) -> bool {
    crate::rules::redirect_segment_rule(component.spec_bytes())
}

pub open spec fn redirect_components_rule(
    components: &[&str], interactive: bool, has_query: bool, result: bool,
) -> bool {
    let parts = components@;
    let count = parts.len();
    let first = parts[0]@;
    let second = parts[1]@;
    let landing = count == 1
        && (first =~= "agent-manager"@ || first =~= "event-gateway"@ || first =~= "image-manager"@
            || first =~= "docs"@ || first =~= "usage"@ || first =~= "bots"@
            || first =~= "profiles"@ || first =~= "marketplace"@);
    let detail = count == 2 && (first =~= "agents"@ || first =~= "sandboxes"@ || first =~= "bots"@
        || (first =~= "docs"@ && second =~= "event-gateway"@));
    let trigger = (first =~= "t"@ && 2 <= count <= 3)
        || (first =~= "triggers"@ && second =~= "manage"@
            && (2 <= count <= 3 || (count == 4 && parts[3]@ =~= "embed"@)));
    let share = count == 3 && first =~= "agent-manager"@ && second =~= "share"@ && interactive && !has_query;
    let profile = count == 3 && (first =~= "profiles"@ || first =~= "marketplace"@)
        && (second =~= "agent"@ || second =~= "workspace"@ || second =~= "sandbox"@);
    let link = count == 5 && first =~= "auth"@ && second =~= "bot-father"@
        && parts[2]@ =~= "link"@ && parts[4]@ =~= "complete"@;
    result == ((landing || detail || trigger || share || profile || link)
        && forall |i: int| 0 <= i < count
            ==> crate::rules::redirect_segment_rule(#[trigger] parts[i].spec_bytes()))
}


pub open spec fn ascii_hex_value(byte: u8) -> Option<u8> {
    if 48 <= byte <= 57 { Some((byte - 48) as u8) }
    else if 65 <= byte <= 70 { Some((byte - 55) as u8) }
    else if 97 <= byte <= 102 { Some((byte - 87) as u8) }
    else { None }
}

pub open spec fn prefill_unit(bytes: Seq<u8>) -> Option<(u8, usize)> {
    if bytes.len() == 0 {
        None
    } else if bytes[0] == 37 && bytes.len() >= 3
        && ascii_hex_value(bytes[1]) is Some && ascii_hex_value(bytes[2]) is Some
    {
        let high = ascii_hex_value(bytes[1])->Some_0;
        let low = ascii_hex_value(bytes[2])->Some_0;
        Some(((16 * high + low) as u8, 3))
    } else if bytes[0] == 43 {
        Some((32, 1))
    } else if crate::rules::identifier_byte_rule(bytes[0]) || bytes[0] == 42 {
        Some((bytes[0], 1))
    } else {
        None
    }
}

pub open spec fn decoded_prefill(bytes: Seq<u8>) -> Option<Seq<u8>>
    decreases bytes.len(),
{
    if bytes.len() == 0 {
        Some(seq![])
    } else {
        match prefill_unit(bytes) {
            Some((byte, units)) if 0 < units <= bytes.len() => {
                match decoded_prefill(bytes.skip(units as int)) {
                    Some(tail) => Some(seq![byte] + tail),
                    None => None,
                }
            },
            _ => None,
        }
    }
}

pub open spec fn decoded_tail(prefix: Seq<u8>, remaining: Seq<u8>) -> Option<Seq<u8>> {
    match decoded_prefill(remaining) {
        Some(tail) => Some(prefix + tail),
        None => None,
    }
}


pub open spec fn redirect_path_rule(bytes: Seq<u8>, result: bool) -> bool {
    result == (bytes.len() <= 256 && !bytes.contains(37))
}

pub open spec fn redirect_query_key_rule(path: &str, key: &str, result: bool) -> bool {
    let sandbox = seq![47u8, 115u8, 97u8, 110u8, 100u8, 98u8, 111u8, 120u8, 101u8, 115u8, 47u8];
    result == ((key@ =~= "setup"@ && path@ =~= "/bots/new"@)
        || (key@ =~= "tab"@ && sandbox.is_prefix_of(path.spec_bytes())))
}

pub open spec fn prefill_encoded_length_rule(bytes: usize, result: bool) -> bool {
    result == (bytes <= 2048)
}

pub open spec fn prefill_text_length_rule(scalars: usize, result: bool) -> bool {
    result == (scalars <= 512)
}

pub open spec fn redirect_query_rule(path: &str, first: Option<&str>, more: bool, allowed: bool) -> bool {
    allowed == (!more && (first is None
        || (first matches Some(key) && redirect_query_key_rule(path, key, true))))
}

pub open spec fn redirect_path_plan_rule(path: &str, plan: RedirectPath) -> bool {
    let bytes = path.spec_bytes();
    let root = path@ == "/"@;
    let absolute = bytes.len() > 0 && bytes[0] == 47u8;
    let components = !root && absolute && redirect_path_rule(bytes, true);
    &&& (plan is Root) == root
    &&& (plan is Components) == components
    &&& (plan is Refuse) == (!root && !components)
}

pub open spec fn decoded_prefill_text_rule(text: &str, allowed: bool) -> bool {
    let scalars = text@;
    allowed == (scalars.len() <= 512
        && cma_types::resource_access::has_non_whitespace(scalars)
        && forall |i: int| 0 <= i < scalars.len() ==> prefill_scalar_rule(#[trigger] scalars[i], false))
}

pub open spec fn task_prefill_prefix_rule(raw: &[u8], remaining: Option<&[u8]>) -> bool {
    let prefix = "/agent-manager?prefill=".spec_bytes();
    match remaining {
        Some(value) => prefix.is_prefix_of(raw@) && value@ == raw@.skip(prefix.len() as int),
        None => !prefix.is_prefix_of(raw@),
    }
}

}
