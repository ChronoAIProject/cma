use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn task_repository_segment_byte(byte: u8) -> bool {
    crate::lifecycle_admission_rules::image_alphanumeric(byte)
        || byte == 95 || byte == 45 || byte == 46
}

pub open spec fn qualifies_task_repository_segment(segment: &str) -> bool {
    let bytes = segment.spec_bytes();
    bytes.len() > 0 && segment@ != "."@ && segment@ != ".."@ && segment@ != ".git"@
        && forall|j: int| 0 <= j < bytes.len() ==> task_repository_segment_byte(#[trigger] bytes[j])
}

pub open spec fn lifecycle_task_repository_segment_rule(segment: &str, result: bool) -> bool {
    result <==> qualifies_task_repository_segment(segment)
}

pub open spec fn lifecycle_repository_source_rule(
    source: RepositorySource<'_>, task: bool, result: bool,
) -> bool {
    result <==> (
        source.scheme@ == "https"@ && source.host.is_some() && source.host.unwrap()@ == "github.com"@
        && source.username@ == ""@ && !source.password && !source.port && !source.query && !source.fragment
        && source.segments@.len() == 2
        && (task ==> forall|i: int| 0 <= i < source.segments@.len()
            ==> qualifies_task_repository_segment(#[trigger] source.segments@[i]))
    )
}

pub open spec fn forbidden_ref_scalar(scalar: char, task: bool) -> bool {
    let n = scalar as u32;
    n < 32 || 127 <= n <= 159 || (task && (scalar.is_whitespace()
        || scalar == '~' || scalar == '^' || scalar == ':' || scalar == '?'
        || scalar == '*' || scalar == '[' || scalar == '\\'))
}

pub open spec fn forbidden_ref_pair(before: u8, after: u8) -> bool {
    (before == 46 && after == 46) || (before == 64 && after == 123)
}

pub open spec fn lifecycle_checkout_ref_rule(reference: &str, task: bool, result: bool) -> bool {
    let bytes = reference.spec_bytes();
    result <==> (
        0 < bytes.len() <= 255
        && (forall|i: int| 0 <= i < reference@.len() ==> !forbidden_ref_scalar(#[trigger] reference@[i], task))
        && (task ==> bytes[0] != 45
            && (forall|i: int| 1 <= i < bytes.len() ==> !forbidden_ref_pair(bytes[i - 1], #[trigger] bytes[i])))
    )
}

}
