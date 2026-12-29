use vstd::prelude::proof;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn delegated_verb_rule(method: &str, result: HttpVerb) -> bool {
    match result {
        HttpVerb::Get => method@ == "GET"@,
        HttpVerb::Post => method@ == "POST"@,
        HttpVerb::Put => method@ == "PUT"@,
        HttpVerb::Delete => method@ == "DELETE"@,
        HttpVerb::Other => method@ != "GET"@ && method@ != "POST"@ && method@ != "PUT"@ && method@ != "DELETE"@,
    }
}

pub open spec fn component_byte_matches(source: Seq<u8>, offset: int, part: Seq<u8>, i: int) -> bool {
    part[i] != b'/' && part[i] != b'?' && source[offset + i] == part[i]
}

pub open spec fn matching_component(source: Seq<u8>, offset: int, part: Seq<u8>) -> bool {
    0 <= offset && offset + part.len() <= source.len()
        && forall |i: int| 0 <= i < part.len() ==> component_byte_matches(source, offset, part, i)
}

pub open spec fn target_component_rule(source: Seq<u8>, offset: usize, part: Seq<u8>, result: Option<usize>) -> bool {
    match result {
        None => !matching_component(source, offset as int, part),
        Some(end) => matching_component(source, offset as int, part) && end == offset + part.len(),
    }
}

pub open spec fn reflected_path_prefix(source: Seq<u8>, parts: Seq<&str>, count: nat) -> Option<int>
    decreases count
{
    if count == 0 {
        Some(0)
    } else {
        match reflected_path_prefix(source, parts, (count - 1) as nat) {
            Some(previous) => {
                let offset = if count == 1 { previous } else { previous + 1 };
                let bytes = parts[(count - 1) as int].spec_bytes();
                if (count == 1 || (previous < source.len() && source[previous] == b'/'))
                    && matching_component(source, offset, bytes) {
                    Some(offset + bytes.len())
                } else { None }
            },
            None => None,
        }
    }
}

proof fn no_more_reflected_parts(source: Seq<u8>, parts: Seq<&str>, failed: nat, end: nat)
    requires failed <= end, reflected_path_prefix(source, parts, failed) is None,
    ensures reflected_path_prefix(source, parts, end) is None,
    decreases end - failed,
{
    if failed < end {
        no_more_reflected_parts(source, parts, failed, (end - 1) as nat);
        reveal_with_fuel(reflected_path_prefix, 2);
    }
}

pub open spec fn delegated_path_projection_rule(target: &str, parts: Seq<&str>, result: bool) -> bool {
    let bytes = target.spec_bytes();
    result == (parts.len() > 0 && match reflected_path_prefix(bytes, parts, parts.len()) {
        Some(end) => end == bytes.len() || end < bytes.len() && bytes[end] == b'?',
        None => false,
    })
}

pub open spec fn canonical_path_part(part: &str) -> bool {
    super::canonical_route_segment_rule(part.spec_bytes(), true)
}

pub open spec fn canonical_parts_rule(parts: Seq<&str>, result: bool) -> bool {
    result == (forall |i: int| 1 <= i < parts.len() ==> canonical_path_part(parts[i]))
}

pub open spec fn graphic_byte(byte: u8) -> bool { 33 <= byte <= 126 }

pub open spec fn graphic_key_rule(key: Option<&str>, result: bool) -> bool {
    result == match key {
        None => false,
        Some(key) => {
            let bytes = key.spec_bytes();
            1 <= bytes.len() <= 256 && forall |i: int| 0 <= i < bytes.len() ==> graphic_byte(#[trigger] bytes[i])
        },
    }
}

pub open spec fn target_punctuation(byte: u8) -> bool { byte != 35 && byte != 92 }

pub open spec fn delegated_target_text_rule(target: &str, result: bool) -> bool {
    let bytes = target.spec_bytes();
    result == (bytes.len() <= 4096 && !super::target_text::has_control(target@)
        && forall |i: int| 0 <= i < bytes.len() ==> target_punctuation(#[trigger] bytes[i]))
}

pub open spec fn delegated_admission_rule(method: HttpVerb, target: &str, parts: Seq<&str>, key: Option<&str>, result: bool) -> bool {
    let read = method is Get;
    result == (delegated_target_text_rule(target, true) && delegated_path_projection_rule(target, parts, true)
        && canonical_parts_rule(parts, true)
        && super::delegated_routes::delegated_route_rule(parts, read, method is Post, method is Put, method is Delete, true)
        && (read || graphic_key_rule(key, true)))
}

pub open spec fn delegated_owner_rule(method: HttpVerb, organization: bool, target: &str, parts: Seq<&str>, result: bool) -> bool {
    result == (organization && method is Post ==> delegated_path_projection_rule(target, parts, true)
        && super::personal_creation_route_rule(parts, false))
}

}
