//! Immutable skill identity, version and locator rules.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("skill_rules_spec.rs");

// Rule — A runtime skill ID is a nonempty ASCII path segment, at most 64 bytes, consisting solely of letters, digits, underscore or hyphen.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_id_rule(id, result)))]
#[allow(clippy::manual_range_contains, clippy::manual_is_ascii_check)]
pub fn skill_id(id: &[u8]) -> bool {
    if id.is_empty() || id.len() > 64 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 < id.len() <= 64,
        0 <= index <= id.len(),
        forall |j: int| 0 <= j < index ==> id_byte(id@[j]),
        decreases id.len() - index,
    ))]
    while index < id.len() {
        let byte = id[index];
        if !(b'a' <= byte && byte <= b'z'
            || b'A' <= byte && byte <= b'Z'
            || b'0' <= byte && byte <= b'9'
            || byte == b'_'
            || byte == b'-')
        {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A decimal component is nonempty ASCII digits, without a leading zero unless it is zero itself.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_decimal_rule(value, result)))]
#[allow(clippy::manual_range_contains, clippy::manual_is_ascii_check)]
pub fn skill_decimal(value: &[u8]) -> bool {
    if value.is_empty() || (value.len() > 1 && value[0] == b'0') {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 < value.len(), value.len() > 1 ==> value@[0] != b'0',
        0 <= index <= value.len(),
        forall |j: int| 0 <= j < index ==> b'0' <= #[trigger] value@[j] <= b'9',
        decreases value.len() - index,
    ))]
    while index < value.len() {
        let byte = value[index];
        if byte < b'0' || byte > b'9' {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A literal response release is exactly two canonical decimal components in the original byte limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_release_rule(value, result)))]
pub fn skill_release(value: &[u8]) -> bool {
    if value.len() < 3 || value.len() > 20 {
        return false;
    }
    let mut dot = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        3 <= value.len() <= 20,
        index <= value.len(),
        dot.is_some() ==> dot.unwrap() < index && value@[dot.unwrap() as int] == b'.',
        forall|i: int| 0 <= i < index && #[trigger] value@[i] == b'.'
            ==> dot.is_some() && dot.unwrap() as int == i,
        decreases value.len() - index,
    ))]
    while index < value.len() {
        if value[index] == b'.' {
            if let Some(_previous) = dot {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    let observed = value@;
                    assert(observed[_previous as int] == b'.');
                    assert(observed[index as int] == b'.');
                    assert(!literal_ornn_release(observed));
                }
                return false;
            }
            dot = Some(index);
        }
        index += 1;
    }
    let Some(dot) = dot else {
        return false;
    };
    let (major, dot_minor) = value.split_at(dot);
    let (_, minor) = dot_minor.split_at(1);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let raw = value@;
        let separator = dot as int;
        assert(major@ == raw.subrange(0, separator));
        assert(minor@ == raw.subrange(separator + 1, raw.len() as int));
        assert(forall|j: int| 0 <= j < raw.len() && #[trigger] raw[j] == b'.' ==> j == separator);
        assert(literal_ornn_release(raw) <==> (decimal_valid(major@) && decimal_valid(minor@)));
    }
    skill_decimal(major) && skill_decimal(minor)
}

// Rule — An Ornn distribution tag is @ followed by 1..=50 lowercase ASCII letters, digits or hyphens, starting with a letter.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_tag_rule(version, result)))]
#[allow(clippy::manual_range_contains, clippy::manual_is_ascii_check)]
pub fn skill_tag(version: &[u8]) -> bool {
    if version.len() < 2
        || version.len() > 51
        || version[0] != b'@'
        || version[1] < b'a'
        || version[1] > b'z'
    {
        return false;
    }
    let mut index = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        2 <= version.len() <= 51, version@[0] == b'@', b'a' <= version@[1] <= b'z',
        1 <= index <= version.len(),
        forall |j: int| 1 <= j < index ==> tag_byte(version@[j]),
        decreases version.len() - index,
    ))]
    while index < version.len() {
        let byte = version[index];
        if !(b'a' <= byte && byte <= b'z' || b'0' <= byte && byte <= b'9' || byte == b'-') {
            return false;
        }
        index += 1;
    }
    true
}

// The control ranges are Unicode General_Category=Cc, used by Rust char::is_control.
// Rule — The actual name occupies 1..=256 UTF-8 bytes, with no surrounding whitespace or control scalars.
#[allow(clippy::needless_as_bytes, reason = "Use the verified UTF-8 byte length")]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_name_rule(name, result)))]
pub fn skill_name(name: &str) -> bool {
    if name.as_bytes().len() > 256 {
        return false;
    }
    let mut edges = name.chars();
    let Some(first) = edges.next() else {
        return false;
    };
    let last = edges.next_back().unwrap_or(first);
    !first.is_whitespace()
        && !last.is_whitespace()
        && !name.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(control: bool => ensures control == ornn_name_control(scalar)))]
            |scalar: char| scalar <= '\u{1f}' || ('\u{7f}' <= scalar && scalar <= '\u{9f}'),
        )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SkillRequest {
    UnsupportedSource,
    UnsafeId,
    InvalidVersion,
    Accepted,
    Unpinned,
}

// Rule — Source is refused before unsafe ID, then missing/empty versions are unpinned and every supplied version must be a release or tag.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_request_rule(ornn, id@, version, result)))]
pub fn skill_request(ornn: bool, id: &[u8], version: Option<&[u8]>) -> SkillRequest {
    if !ornn {
        return SkillRequest::UnsupportedSource;
    }
    if !skill_id(id) {
        return SkillRequest::UnsafeId;
    }
    match version {
        None | Some([]) => SkillRequest::Unpinned,
        Some(value) if skill_release(value) || skill_tag(value) => SkillRequest::Accepted,
        Some(_) => SkillRequest::InvalidVersion,
    }
}

// Rule — Persisted material is limited to 32 entries.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_limit_rule(count, result)))]
pub fn skill_limit(count: usize) -> bool {
    count <= 32
}

// Rule — A persisted row has the supported source, actual safe ID and optional name, canonical release and exact SHA-256 spelling.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_material_rule(row, result)))]
pub fn skill_material(row: &OrnnPersisted<'_>) -> bool {
    row.source_is_ornn
        && skill_id(row.id.as_bytes())
        && match row.name {
            Some(name) => skill_name(name),
            None => true,
        }
        && skill_release(row.release.as_bytes())
        && crate::rules::history_digest_valid(row.digest)
}

// Rule — Selection has exactly one output per requested reference.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_count_rule(requested, selected, result)))]
pub fn skill_count(requested: usize, selected: usize) -> bool {
    requested == selected
}

// Rule — The runtime must receive the exact resolved ID, pinned version, archive digest. The caller independently qualifies its locator.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_skill_rule(id, selected_id, version, selected_version, digest, selected_digest, result)))]
pub fn runtime_skill(
    id: &str,
    selected_id: &str,
    version: Option<&str>,
    selected_version: &str,
    digest: &str,
    selected_digest: &str,
) -> bool {
    id == selected_id && version == Some(selected_version) && digest == selected_digest
}

// Rule — Constructed skill URLs remain within 2048 bytes and have a host, no credentials and no fragment.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_url_rule(bytes, host, no_username, no_password, no_fragment, result)))]
pub fn skill_url(
    bytes: usize,
    host: bool,
    no_username: bool,
    no_password: bool,
    no_fragment: bool,
) -> bool {
    bytes <= 2048 && host && no_username && no_password && no_fragment
}

// Rule — A platform origin is exactly the canonical HTTPS origin with no userinfo, path beyond /, query or fragment.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_origin_rule(bytes, raw, canonical, scheme, host, no_username, no_password, path, no_query, no_fragment, result)))]
#[allow(clippy::too_many_arguments)]
pub fn skill_origin(
    bytes: usize,
    raw: &str,
    canonical: &str,
    scheme: &str,
    host: bool,
    no_username: bool,
    no_password: bool,
    path: &str,
    no_query: bool,
    no_fragment: bool,
) -> bool {
    bytes <= 2048
        && raw == canonical
        && scheme == "https"
        && host
        && no_username
        && no_password
        && path == "/"
        && no_query
        && no_fragment
}

/// Parent and child identities taken from the admitted records.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LineageFacts<'a> {
    pub agent: &'a str,
    pub agent_sandbox: &'a str,
    pub agent_workspace: &'a str,
    pub agent_worktree: &'a str,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub sandbox_owner: &'a str,
    pub workspace: &'a str,
    pub workspace_sandbox: &'a str,
    pub workspace_owner: &'a str,
    pub worktree: &'a str,
    pub worktree_workspace: &'a str,
    pub worktree_sandbox: &'a str,
    pub worktree_owner: &'a str,
    pub worktree_agent: Option<&'a str>,
    pub actual_path: &'a str,
    pub expected_path: &'a str,
    pub branch_matches: bool,
    pub resolved_commit: Option<&'a str>,
    pub base_commit: &'a str,
    pub no_runtime_effects: bool,
    pub same_lifecycle: bool,
}

// Rule — Every admitted parent must identify the same owning Agent and Sandbox. An unpinned base is allowed solely for an empty pre-effect lifecycle origin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lineage_rule(facts, result)))]
pub fn lineage_valid(facts: LineageFacts<'_>) -> bool {
    facts.sandbox == facts.agent_sandbox
        && facts.sandbox_owner == facts.owner
        && facts.workspace == facts.agent_workspace
        && facts.workspace_sandbox == facts.sandbox
        && facts.workspace_owner == facts.owner
        && facts.worktree == facts.agent_worktree
        && facts.worktree_workspace == facts.workspace
        && facts.worktree_sandbox == facts.sandbox
        && facts.worktree_owner == facts.owner
        && facts.worktree_agent == Some(facts.agent)
        && facts.actual_path == facts.expected_path
        && facts.branch_matches
        && (facts.resolved_commit == Some(facts.base_commit)
            || (facts.base_commit.is_empty() && facts.no_runtime_effects && facts.same_lifecycle))
}

// Rule — Without a composed warm skill source, an empty request succeeds and any nonempty request returns the unavailable detail.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures default_warm_skill_call_rule(count, result)))]
pub fn default_warm_skill_call(count: usize) -> Result<(), &'static str> {
    if count == 0 {
        Ok(())
    } else {
        Err("public warm skill source is not composed")
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OrnnReference<'a> {
    pub source_is_ornn: bool,
    pub id: &'a str,
    pub version: Option<&'a [u8]>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OrnnRoster {
    TooMany,
    Empty,
    Invalid(usize, SkillRequest),
    Duplicate(usize),
    Admit,
}

// Rule — The current row duplicates a reference exactly when its original ID occurs at an earlier position.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires at < references@.len(), ensures ornn_roster_duplicate_rule(references, at, result)))]
pub fn ornn_roster_duplicate(references: &[OrnnReference<'_>], at: usize) -> bool {
    let id = references[at].id;
    let mut earlier = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        at < references@.len(),
        earlier <= at,
        id@ == references@[at as int].id@,
        forall|j: int| 0 <= j < earlier ==> (#[trigger] references@[j]).id@ != id@,
        decreases at - earlier,
    ))]
    while earlier < at {
        if references[earlier].id == id {
            return true;
        }
        earlier += 1;
    }
    false
}

// Rule — After the roster bound and empty check, refuse the first invalid or duplicate reference. Validate the actual request before duplicate refusal at the same index.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ornn_roster_rule(references, result)))]
pub fn ornn_roster(references: &[OrnnReference<'_>]) -> OrnnRoster {
    if !skill_limit(references.len()) {
        return OrnnRoster::TooMany;
    }
    if references.is_empty() {
        return OrnnRoster::Empty;
    }
    let mut at = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 < references.len() <= 32,
        at <= references.len(),
        forall|j: int| 0 <= j < at ==> ornn_roster_row_admitted(references@, j),
        decreases references.len() - at,
    ))]
    while at < references.len() {
        let row = &references[at];
        let request = skill_request(row.source_is_ornn, row.id.as_bytes(), row.version);
        match request {
            SkillRequest::Unpinned | SkillRequest::Accepted => (),
            _ => return OrnnRoster::Invalid(at, request),
        }
        if ornn_roster_duplicate(references, at) {
            return OrnnRoster::Duplicate(at);
        }
        at += 1;
    }
    OrnnRoster::Admit
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OrnnPersisted<'a> {
    pub source_is_ornn: bool,
    pub id: &'a str,
    pub name: Option<&'a str>,
    pub release: &'a str,
    pub digest: &'a [u8],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OrnnPersistedRoster {
    TooMany,
    Invalid(usize),
    Admit,
}

// Rule — A persisted identity duplicates one of the earlier original rows exactly when their IDs are equal.
#[cfg_attr(verus_keep_ghost, verus_spec(out => requires at < rows@.len(), ensures ornn_persisted_duplicate_rule(rows, at, out)))]
pub fn ornn_persisted_duplicate(rows: &[OrnnPersisted<'_>], at: usize) -> bool {
    let row = &rows[at];
    let mut earlier = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        earlier <= at < rows.len(),
        forall|j: int| 0 <= j < earlier ==> (#[trigger] rows@[j]).id@ != row.id@,
        row.id@ == rows@[at as int].id@,
        decreases at - earlier,
    ))]
    while earlier < at {
        if rows[earlier].id == row.id {
            return true;
        }
        earlier += 1;
    }
    false
}

// Rule — Every accepted prefix consists of complete, distinct, valid persisted rows.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures ornn_persisted_roster_rule(rows, out)))]
pub fn ornn_persisted_roster(rows: &[OrnnPersisted<'_>]) -> OrnnPersistedRoster {
    if !skill_limit(rows.len()) {
        return OrnnPersistedRoster::TooMany;
    }
    let mut at = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        at <= rows.len() <= 32,
        forall|j: int| 0 <= j < at ==> ornn_persisted_admitted(rows@, j),
        decreases rows.len() - at,
    ))]
    while at < rows.len() {
        let row = &rows[at];
        if !skill_material(row) {
            return OrnnPersistedRoster::Invalid(at);
        }
        if ornn_persisted_duplicate(rows, at) {
            return OrnnPersistedRoster::Invalid(at);
        }
        at += 1;
    }
    OrnnPersistedRoster::Admit
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SelectedOrnnSkill<'a> {
    pub source_is_ornn: bool,
    pub id: &'a str,
    pub release: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OrnnSelection {
    CountChanged,
    InvalidReference(usize, SkillRequest),
    Changed(usize),
    Admit,
}

// Rule — Preserve each actual source and ID. An original literal release pins the exact selected release.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures skill_pin_rule(wanted, got, out)))]
pub fn skill_pin(wanted: &OrnnReference<'_>, got: &SelectedOrnnSkill<'_>) -> bool {
    if wanted.source_is_ornn != got.source_is_ornn || wanted.id != got.id {
        return false;
    }
    match wanted.version {
        Some(version) if skill_release(version) => {
            let observed = got.release.as_bytes();
            let prefix = crate::rules::byte_prefix(observed, version);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                if prefix && observed.len() == version.len() {
                    assert(observed@ =~= version@);
                }
            }
            prefix && observed.len() == version.len()
        },
        _ => true,
    }
}

// Rule — Align every selected row with its original request in order. Request validation wins over mismatch at its index.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures ornn_selection_rule(wanted, got, out)))]
pub fn ornn_selection(wanted: &[OrnnReference<'_>], got: &[SelectedOrnnSkill<'_>]) -> OrnnSelection {
    if !skill_count(wanted.len(), got.len()) {
        return OrnnSelection::CountChanged;
    }
    let mut at = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        wanted.len() == got.len(),
        at <= wanted.len(),
        forall|j: int| 0 <= j < at ==> ornn_selection_admitted(wanted@, got@, j),
        decreases wanted.len() - at,
    ))]
    while at < wanted.len() {
        let original = &wanted[at];
        let request = skill_request(original.source_is_ornn, original.id.as_bytes(), original.version);
        match request {
            SkillRequest::Accepted | SkillRequest::Unpinned => (),
            _ => return OrnnSelection::InvalidReference(at, request),
        }
        if !skill_pin(original, &got[at]) {
            return OrnnSelection::Changed(at);
        }
        at += 1;
    }
    OrnnSelection::Admit
}
