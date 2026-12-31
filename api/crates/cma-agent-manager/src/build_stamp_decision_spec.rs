verus! {

pub open spec fn sha_hex(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn build_sha_rule(sha: Seq<u8>, valid: bool) -> bool {
    valid == (sha.len() == 40
        && (forall|i: int| 0 <= i < sha.len() ==> sha_hex(#[trigger] sha[i]))
        && (exists|i: int| 0 <= i < sha.len() && #[trigger] sha[i] != 48))
}

pub open spec fn build_git_rule(version: Seq<u8>, sha: Seq<u8>, valid: bool) -> bool {
    valid == (version.len() == 16 && sha.len() >= 12
        && version[0] == 103 && version[1] == 105 && version[2] == 116 && version[3] == 45
        && (forall|i: int| 0 <= i < 12 ==> #[trigger] version[i + 4] == sha[i]))
}

pub open spec fn release_start(core: Seq<u8>) -> int {
    if core.len() > 0 && core[0] == 118 { 1 } else { 0 }
}

pub open spec fn release_dots(core: Seq<u8>, start: int, end: int) -> int
    decreases end - start
{
    if end <= start { 0 } else {
        release_dots(core, start, end - 1) + if core[end - 1] == 46 { 1int } else { 0int }
    }
}

pub open spec fn release_core_byte(core: Seq<u8>, start: int, i: int) -> bool {
    48 <= core[i] <= 57 || (core[i] == 46 && i > start && core[i - 1] != 46)
}

pub open spec fn release_core_rule(core: Seq<u8>, valid: bool) -> bool {
    let start = release_start(core);
    valid == (start < core.len() && core[core.len() - 1] != 46
        && release_dots(core, start, core.len() as int) == 2
        && (forall|i: int| start <= i < core.len() ==> #[trigger] release_core_byte(core, start, i)))
}

pub open spec fn release_suffix_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == 45 || byte == 46
}

pub open spec fn release_suffix_rule(part: Seq<u8>, valid: bool) -> bool {
    valid == (part.len() > 0
        && (forall|i: int| 0 <= i < part.len() ==> release_suffix_byte(#[trigger] part[i])))
}

pub open spec fn release_version_rule(core: bool, prerelease: Option<bool>, metadata: Option<bool>, valid: bool) -> bool {
    valid <==> core && prerelease != Some(false) && metadata != Some(false)
}

pub open spec fn release_delimiter_at(text: Seq<u8>, delimiter: u8, offset: int) -> bool {
    0 <= offset < text.len() && text[offset] == delimiter
        && forall|i: int| 0 <= i < offset ==> #[trigger] text[i] != delimiter
}

pub open spec fn release_delimiter_rule(input: Seq<u8>, delimiter: u8, parts: (&[u8], Option<&[u8]>)) -> bool {
    let head = parts.0@;
    match parts.1 {
        None => head == input && !input.contains(delimiter),
        Some(suffix) => release_delimiter_at(input, delimiter, head.len() as int)
            && head == input.take(head.len() as int) && suffix@ == input.skip(head.len() as int + 1),
    }
}

pub open spec fn release_fields(text: Seq<u8>, delimiter: u8, head: Seq<u8>, tail: Option<Seq<u8>>) -> bool {
    match tail {
        None => head == text && !text.contains(delimiter),
        Some(suffix) => release_delimiter_at(text, delimiter, head.len() as int)
            && head == text.take(head.len() as int) && suffix == text.skip(head.len() as int + 1),
    }
}

proof fn lemma_release_fields_unique(
    text: Seq<u8>, delimiter: u8, first: Seq<u8>, first_tail: Option<Seq<u8>>,
    second: Seq<u8>, second_tail: Option<Seq<u8>>,
)
    requires release_fields(text, delimiter, first, first_tail),
        release_fields(text, delimiter, second, second_tail),
    ensures first == second, first_tail == second_tail,
{
    if first_tail is Some && second_tail is Some {
        if first.len() < second.len() {
            assert(text[first.len() as int] != delimiter);
        } else if second.len() < first.len() {
            assert(text[second.len() as int] != delimiter);
        }
    } else if first_tail is Some {
        assert(text.contains(delimiter));
    } else if second_tail is Some {
        assert(text.contains(delimiter));
    }
}

pub open spec fn release_stamp_text_rule(version: Seq<u8>, valid: bool) -> bool {
    valid == (exists|release: Seq<u8>, core: Seq<u8>, pre: Option<Seq<u8>>, meta: Option<Seq<u8>>|
        #![trigger release_fields(version, 43, release, meta), release_fields(release, 45, core, pre)]
        release_fields(version, 43, release, meta) && release_fields(release, 45, core, pre)
        && release_core_rule(core, true)
        && (pre is None || release_suffix_rule(pre->0, true))
        && (meta is None || release_suffix_rule(meta->0, true)))
}

pub open spec fn build_stamp_rule(sha: bool, git_version: bool, release_version: bool, valid: bool) -> bool {
    valid <==> sha && (git_version || release_version)
}

pub open spec fn build_http_status_rule(stamped: bool, status: u16) -> bool {
    (stamped && status == 200) || (!stamped && status == 503)
}

}
