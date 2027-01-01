use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub open spec fn id_byte(value: u8) -> bool {
    b'a' <= value <= b'z' || b'A' <= value <= b'Z' || b'0' <= value <= b'9' || value == b'_' || value == b'-'
}
pub open spec fn id_valid(id: Seq<u8>) -> bool {
    1 <= id.len() <= 64 && forall |i: int| 0 <= i < id.len() ==> id_byte(id[i])
}
pub open spec fn skill_id_rule(id: &[u8], result: bool) -> bool {
    result == id_valid(id@)
}
pub open spec fn decimal_valid(value: Seq<u8>) -> bool {
    value.len() > 0 && (value.len() == 1 || value[0] != b'0')
        && forall |i: int| 0 <= i < value.len() ==> b'0' <= #[trigger] value[i] <= b'9'
}
pub open spec fn skill_decimal_rule(value: &[u8], result: bool) -> bool {
    result == decimal_valid(value@)
}
pub open spec fn literal_ornn_release(bytes: Seq<u8>) -> bool {
    3 <= bytes.len() <= 20
        && exists|dot: int| 0 < dot < bytes.len() - 1
            && #[trigger] bytes[dot] == b'.'
            && (forall|j: int| 0 <= j < bytes.len() && #[trigger] bytes[j] == b'.' ==> j == dot)
            && decimal_valid(bytes.subrange(0, dot))
            && decimal_valid(bytes.subrange(dot + 1, bytes.len() as int))
}

pub open spec fn skill_release_rule(value: &[u8], result: bool) -> bool {
    result <==> literal_ornn_release(value@)
}

pub open spec fn tag_byte(value: u8) -> bool {
    b'a' <= value <= b'z' || b'0' <= value <= b'9' || value == b'-'
}
pub open spec fn tag_valid(value: Seq<u8>) -> bool {
    2 <= value.len() <= 51 && value[0] == b'@' && b'a' <= value[1] <= b'z'
        && forall |i: int| 1 <= i < value.len() ==> tag_byte(value[i])
}
pub open spec fn skill_tag_rule(version: &[u8], result: bool) -> bool {
    result == tag_valid(version@)
}
pub open spec fn ornn_name_control(scalar: char) -> bool {
    let code = scalar as u32;
    code < 32 || 127 <= code < 160
}

pub open spec fn valid_ornn_name(name: &str) -> bool {
    let scalars = name@;
    1 <= name.spec_bytes().len() <= 256 && scalars.len() > 0
        && !scalars[0].is_whitespace() && !scalars.last().is_whitespace()
        && !(exists|i: int| 0 <= i < scalars.len() && ornn_name_control(#[trigger] scalars[i]))
}

pub open spec fn skill_name_rule(name: &str, result: bool) -> bool {
    result <==> valid_ornn_name(name)
}

pub open spec fn skill_request_rule(ornn: bool, id: Seq<u8>, version: Option<&[u8]>, result: SkillRequest) -> bool {
    match result {
        SkillRequest::UnsupportedSource => !ornn,
        SkillRequest::UnsafeId => ornn && !id_valid(id),
        SkillRequest::Unpinned => ornn && id_valid(id) && (version.is_none() || version.unwrap()@.len() == 0),
        SkillRequest::Accepted => ornn && id_valid(id) && version.is_some() && version.unwrap()@.len() > 0 && (literal_ornn_release(version.unwrap()@) || tag_valid(version.unwrap()@)),
        SkillRequest::InvalidVersion => ornn && id_valid(id) && version.is_some() && version.unwrap()@.len() > 0 && !literal_ornn_release(version.unwrap()@) && !tag_valid(version.unwrap()@),
    }
}
pub open spec fn skill_limit_rule(count: usize, result: bool) -> bool {
    result == (count <= 32)
}
pub open spec fn skill_material_rule(row: &OrnnPersisted<'_>, result: bool) -> bool {
    result <==> ornn_material_qualified(row)
}
pub open spec fn skill_count_rule(requested: usize, selected: usize, result: bool) -> bool {
    result == (requested == selected)
}
pub open spec fn runtime_skill_rule(id: &str, selected_id: &str, version: Option<&str>, selected_version: &str, digest: &str, selected_digest: &str, result: bool) -> bool {
    result == (id@ == selected_id@ && version.is_some() && version.unwrap()@ == selected_version@ && digest@ == selected_digest@)
}
pub open spec fn skill_url_rule(bytes: usize, host: bool, no_username: bool, no_password: bool, no_fragment: bool, result: bool) -> bool {
    result == (bytes <= 2048 && host && no_username && no_password && no_fragment)
}
pub open spec fn skill_origin_rule(bytes: usize, raw: &str, canonical: &str, scheme: &str, host: bool, no_username: bool, no_password: bool, path: &str, no_query: bool, no_fragment: bool, result: bool) -> bool {
    result == (bytes <= 2048 && raw@ == canonical@ && scheme@ == "https"@ && host && no_username && no_password && path@ == "/"@ && no_query && no_fragment)
}
pub open spec fn lineage_rule(f: LineageFacts, result: bool) -> bool {
    result == (f.sandbox@ == f.agent_sandbox@ && f.workspace_sandbox@ == f.sandbox@
        && f.worktree_sandbox@ == f.sandbox@ && f.workspace@ == f.agent_workspace@
        && f.worktree_workspace@ == f.workspace@ && f.worktree@ == f.agent_worktree@
        && f.worktree_agent.is_some() && f.worktree_agent.unwrap()@ == f.agent@
        && f.sandbox_owner@ == f.owner@ && f.workspace_owner@ == f.owner@
        && f.worktree_owner@ == f.owner@ && f.actual_path@ == f.expected_path@ && f.branch_matches
        && ((f.resolved_commit.is_some() && f.resolved_commit.unwrap()@ == f.base_commit@)
            || (f.base_commit@.len() == 0 && f.no_runtime_effects && f.same_lifecycle)))
}
}

verus! {
pub open spec fn default_warm_skill_call_rule(count: usize, result: Result<(), &str>) -> bool {
    (result is Ok <==> count == 0)
        && (result is Err ==> result->Err_0@ == "public warm skill source is not composed"@)
}
}

verus! {
pub open spec fn ornn_roster_has_prior(rows: Seq<OrnnReference<'_>>, at: int) -> bool {
    exists|j: int| 0 <= j < at && (#[trigger] rows[j]).id@ == rows[at].id@
}

pub open spec fn ornn_roster_duplicate_rule(rows: &[OrnnReference<'_>], at: usize, result: bool) -> bool {
    result <==> ornn_roster_has_prior(rows@, at as int)
}

pub open spec fn ornn_roster_row_valid(row: OrnnReference<'_>) -> bool {
    row.source_is_ornn && id_valid(row.id.spec_bytes()) && (
        row.version.is_none() || row.version.unwrap()@.len() == 0
            || literal_ornn_release(row.version.unwrap()@) || tag_valid(row.version.unwrap()@))
}

pub open spec fn ornn_roster_row_admitted(rows: Seq<OrnnReference<'_>>, at: int) -> bool {
    ornn_roster_row_valid(rows[at]) && !ornn_roster_has_prior(rows, at)
}

pub open spec fn ornn_roster_rule(rows: &[OrnnReference<'_>], result: OrnnRoster) -> bool {
    let rows = rows@;
    let eligible = 0 < rows.len() <= 32;
    match result {
        OrnnRoster::TooMany => rows.len() > 32,
        OrnnRoster::Empty => rows.len() == 0,
        OrnnRoster::Admit => eligible && forall|j: int| 0 <= j < rows.len() ==> ornn_roster_row_admitted(rows, j),
        OrnnRoster::Invalid(at, reason) => {
            let row = rows[at as int];
            eligible && at < rows.len() && !ornn_roster_row_valid(row)
                && skill_request_rule(row.source_is_ornn, row.id.spec_bytes(), row.version, reason)
                && forall|j: int| 0 <= j < at ==> ornn_roster_row_admitted(rows, j)
        },
        OrnnRoster::Duplicate(at) => eligible && at < rows.len() && ornn_roster_row_valid(rows[at as int])
            && ornn_roster_has_prior(rows, at as int)
            && forall|j: int| 0 <= j < at ==> ornn_roster_row_admitted(rows, j),
    }
}
}

verus! {

pub open spec fn ornn_material_qualified(row: &OrnnPersisted<'_>) -> bool {
    row.source_is_ornn && id_valid(row.id.spec_bytes())
        && (row.name.is_none() || valid_ornn_name(row.name.unwrap()))
        && literal_ornn_release(row.release.spec_bytes())
        && row.digest@.len() == 64
        && (forall|j: int| 0 <= j < row.digest@.len() ==> crate::rules::lower_hex(#[trigger] row.digest@[j]))
}

pub open spec fn ornn_persisted_duplicate_rule(rows: &[OrnnPersisted<'_>], at: usize, out: bool) -> bool {
    out <==> (exists|earlier: int| 0 <= earlier < at && (#[trigger] rows@[earlier]).id@ == rows@[at as int].id@)
}

pub open spec fn ornn_persisted_admitted(rows: Seq<OrnnPersisted<'_>>, at: int) -> bool {
    ornn_material_qualified(&rows[at])
        && !(exists|earlier: int| 0 <= earlier < at && (#[trigger] rows[earlier]).id@ == rows[at].id@)
}

pub open spec fn ornn_persisted_roster_rule(rows: &[OrnnPersisted<'_>], out: OrnnPersistedRoster) -> bool {
    let rows = rows@;
    match out {
        OrnnPersistedRoster::TooMany => rows.len() > 32,
        OrnnPersistedRoster::Invalid(at) => rows.len() <= 32 && at < rows.len()
            && !ornn_persisted_admitted(rows, at as int)
            && (forall|i: int| 0 <= i < at ==> ornn_persisted_admitted(rows, i)),
        OrnnPersistedRoster::Admit => rows.len() <= 32
            && (forall|i: int| 0 <= i < rows.len() ==> ornn_persisted_admitted(rows, i)),
    }
}

}

verus! {
pub open spec fn ornn_pin(wanted: &OrnnReference<'_>, got: &SelectedOrnnSkill<'_>) -> bool {
    wanted.source_is_ornn == got.source_is_ornn && wanted.id@ == got.id@
        && (wanted.version.is_some() && literal_ornn_release(wanted.version.unwrap()@)
            ==> wanted.version.unwrap()@ == got.release.spec_bytes())
}

pub open spec fn skill_pin_rule(wanted: &OrnnReference<'_>, got: &SelectedOrnnSkill<'_>, out: bool) -> bool {
    out <==> ornn_pin(wanted, got)
}

pub open spec fn ornn_selection_admitted(
    wanted: Seq<OrnnReference<'_>>, got: Seq<SelectedOrnnSkill<'_>>, at: int,
) -> bool {
    ornn_roster_row_valid(wanted[at]) && ornn_pin(&wanted[at], &got[at])
}

pub open spec fn ornn_selection_rule(
    wanted: &[OrnnReference<'_>], got: &[SelectedOrnnSkill<'_>], out: OrnnSelection,
) -> bool {
    let wanted = wanted@;
    let got = got@;
    let same_count = wanted.len() == got.len();
    match out {
        OrnnSelection::Admit => same_count && forall|j: int| 0 <= j < wanted.len()
            ==> ornn_selection_admitted(wanted, got, j),
        OrnnSelection::CountChanged => !same_count,
        OrnnSelection::InvalidReference(at, reason) => {
            let original = wanted[at as int];
            same_count && at < wanted.len() && !ornn_roster_row_valid(original)
                && skill_request_rule(original.source_is_ornn, original.id.spec_bytes(), original.version, reason)
                && forall|j: int| 0 <= j < at ==> ornn_selection_admitted(wanted, got, j)
        },
        OrnnSelection::Changed(at) => same_count && at < wanted.len()
            && ornn_roster_row_valid(wanted[at as int]) && !ornn_pin(&wanted[at as int], &got[at as int])
            && forall|j: int| 0 <= j < at ==> ornn_selection_admitted(wanted, got, j),
    }
}
}
