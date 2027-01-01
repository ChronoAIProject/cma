use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn activity_source_identity(value: &RuntimeActivitySourceContext)
    -> (Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>,
        u32, bool, u32, RuntimeActivityCoverage)
{
    (value.source_id@, value.adapter_version@, value.policy_id@, value.producer_id@,
        value.database_id@, value.api_image@, value.source_revision@, value.process_incarnation@,
        value.serving_processes, value.replica_mode, value.clock_uncertainty_ms, value.coverage)
}

pub open spec fn activity_source_equality_rule(
    first: &RuntimeActivitySourceContext, other: &RuntimeActivitySourceContext, result: bool,
) -> bool {
    result == (activity_source_identity(first) == activity_source_identity(other))
}

pub open spec fn activity_desktop_identity(value: &RuntimeActivityDesktop)
    -> (Seq<char>, Seq<char>, u64, u32)
{
    (value.process_incarnation@, value.tracking_incarnation@, value.activity_epoch, value.opening_or_open)
}

pub open spec fn activity_desktop_equality_rule(
    first: &RuntimeActivityDesktop, other: &RuntimeActivityDesktop, result: bool,
) -> bool {
    result == (activity_desktop_identity(first) == activity_desktop_identity(other))
}

pub open spec fn activity_source_rule(
    processes: u32, replica: bool, uncertainty: u32, coverage: &RuntimeActivityCoverage, result: bool,
) -> bool {
    result == (processes == 1 && !replica && uncertainty <= 1_000
        && (coverage is MonotonicWritersV1 || coverage is MemoryFixtureV1))
}

pub open spec fn activity_context_rule(
    processes: u32, replica: bool, uncertainty: u32, coverage: &RuntimeActivityCoverage,
    names: &[&str; 8], result: bool,
) -> bool {
    let qualified = processes == 1 && !replica && uncertainty <= 1_000 && !(coverage is Unqualified);
    let complete = forall|i: int| 0 <= i < 8 ==> activity_source_name_rule(#[trigger] names@[i], true);
    result == (qualified && complete)
}

pub open spec fn activity_printable(scalar: char) -> bool {
    32 <= scalar as u32 <= 126 || 160 <= scalar as u32
}

pub open spec fn activity_source_name_rule(value: &str, result: bool) -> bool {
    let spelling = value@;
    result == (value.spec_bytes().len() <= 512
        && (exists|i: int| 0 <= i < spelling.len() && !(#[trigger] spelling[i]).is_whitespace())
        && (forall|i: int| 0 <= i < spelling.len() ==> activity_printable(#[trigger] spelling[i])))
}

pub open spec fn activity_identity_rule(value: &str, result: bool) -> bool {
    result == (0 < value.spec_bytes().len() <= 512)
}

pub open spec fn activity_header_rule(
    start: i64, end: i64, seconds: u32, storage: &str, producer: &str, desktop: &str, tracking: &str,
    result: bool,
) -> bool {
    result == (0 < start <= end && end as int - start as int <= 5_000
        && seconds > 0 && producer@ == desktop@
        && 0 < storage.spec_bytes().len() <= 512 && 0 < tracking.spec_bytes().len() <= 512)
}

pub open spec fn activity_watermark_rule(
    first_seconds: u32, first_increment: u32, last_seconds: u32, last_increment: u32, result: bool,
) -> bool {
    let first = first_seconds as int * 4_294_967_296 + first_increment as int;
    let last = last_seconds as int * 4_294_967_296 + last_increment as int;
    result == (first <= last)
}

}
