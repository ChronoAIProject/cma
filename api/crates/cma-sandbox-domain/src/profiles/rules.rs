#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_COMMAND_BYTES: usize = 4_096;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ProfileCommandKind {
    SingleLine,
    Multiline,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_command_kind_rule(bytes, result)))]
pub fn classify_profile_command(bytes: &[u8]) -> Option<ProfileCommandKind> {
    if bytes.is_empty() || bytes.len() > MAX_COMMAND_BYTES {
        return None;
    }
    let mut index = 0;
    let mut multiline = false;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(),
            0 < bytes.len() <= MAX_COMMAND_BYTES,
            forall|i: int| 0 <= i < index ==> #[trigger] bytes@[i] != 0,
            multiline <==> exists|i: int| 0 <= i < index && #[trigger] bytes@[i] == b'\n',
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        match bytes[index] {
            0 => return None,
            b'\n' => multiline = true,
            _ => {}
        }
        index += 1;
    }
    Some(if multiline {
        ProfileCommandKind::Multiline
    } else {
        ProfileCommandKind::SingleLine
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_command_admission_rule(kind, complete_heredoc, refusal, result)))]
pub fn require_profile_command<E>(
    kind: Option<ProfileCommandKind>,
    complete_heredoc: bool,
    refusal: E,
) -> Result<(), E> {
    match kind {
        Some(ProfileCommandKind::SingleLine) => Ok(()),
        Some(ProfileCommandKind::Multiline) if complete_heredoc => Ok(()),
        _ => Err(refusal),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures heredoc_marker_rule(line, result)))]
pub fn first_heredoc_marker(line: &[u8]) -> Option<usize> {
    if line.len() < 2 {
        return None;
    }
    let end = line.len() - 1;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= end,
            end + 1 == line.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] line@[i] != b'<' || line@[i + 1] != b'<',
        decreases end - index,
    ))]
    while index < end {
        if line[index] == b'<' && line[index + 1] == b'<' {
            return Some(index);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures heredoc_token_end_rule(declaration, result)))]
pub fn heredoc_token_end(declaration: &[u8]) -> usize {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= declaration.len(),
            forall|i: int| 0 <= i < index ==> !heredoc_ascii_space(#[trigger] declaration@[i]),
        decreases declaration.len() - index,
    ))]
    while index < declaration.len() {
        if matches!(declaration[index], b' ' | b'\t' | b'\n' | b'\x0c' | b'\r') {
            return index;
        }
        index += 1;
    }
    index
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures heredoc_delimiter_bounds_rule(token, result)))]
pub fn heredoc_delimiter_bounds(token: &[u8]) -> (usize, usize) {
    let length = token.len();
    if length >= 2 && matches!(token[0], b'\'' | b'"') && token[0] == token[length - 1] {
        (1, length - 1)
    } else {
        (0, length)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures heredoc_terminator_rule(line, delimiter, strip_tabs, result)))]
pub fn matches_heredoc_terminator(line: &[u8], delimiter: &[u8], strip_tabs: bool) -> bool {
    if delimiter.is_empty() || delimiter.len() > line.len() {
        return false;
    }
    let prefix_len = line.len() - delimiter.len();
    if strip_tabs {
        if delimiter[0] == b'\t' {
            return false;
        }
    } else if prefix_len != 0 {
        return false;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= prefix_len,
            prefix_len + delimiter.len() == line.len(),
            !delimiter.is_empty(),
            strip_tabs ==> delimiter@[0] != b'\t',
            !strip_tabs ==> prefix_len == 0,
            forall|i: int| 0 <= i < index ==> #[trigger] line@[i] == b'\t',
        decreases prefix_len - index,
    ))]
    while index < prefix_len {
        if line[index] != b'\t' {
            return false;
        }
        index += 1;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant prefix_len + delimiter.len() == line.len(),
            index <= delimiter.len(),
            !delimiter.is_empty(),
            strip_tabs ==> delimiter@[0] != b'\t',
            !strip_tabs ==> prefix_len == 0,
            forall|i: int| 0 <= i < prefix_len ==> #[trigger] line@[i] == b'\t',
            forall|i: int| 0 <= i < index ==> line@[prefix_len + i] == #[trigger] delimiter@[i],
        decreases delimiter.len() - index,
    ))]
    while index < delimiter.len() {
        if line[prefix_len + index] != delimiter[index] {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct HeredocLine<'a> {
    pub text: &'a [u8],
    pub declaration: Option<(&'a [u8], bool)>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures complete_heredoc_rule(lines, result)))]
pub fn contains_heredoc_pair(lines: &[HeredocLine<'_>]) -> bool {
    let mut start = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant start <= lines.len(),
            forall|i: int, j: int| 0 <= i < start && i < j < lines.len()
                ==> !(#[trigger] complete_heredoc_pair(lines@, i, j)),
        decreases lines.len() - start,
    ))]
    while start < lines.len() {
        if let Some((delimiter, strip_tabs)) = lines[start].declaration {
            let mut end = start + 1;
            #[cfg_attr(verus_keep_ghost, verus_spec(
                invariant start < end <= lines.len(),
                    lines@[start as int].declaration == Some((delimiter, strip_tabs)),
                    forall|i: int,j: int| 0 <= i < start && i < j < lines.len()
                        ==> !(#[trigger] complete_heredoc_pair(lines@, i, j)),
                    forall|j: int| start < j < end
                        ==> !(#[trigger] complete_heredoc_pair(lines@, start as int, j)),
                decreases lines.len() - end,
            ))]
            while end < lines.len() {
                if matches_heredoc_terminator(lines[end].text, delimiter, strip_tabs) {
                    #[cfg(verus_keep_ghost)]
                    ::vstd::prelude::proof! {
                        assert(complete_heredoc_pair(lines@, start as int, end as int));
                    }
                    return true;
                }
                end += 1;
            }
        }
        start += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_image_rule(value.spec_bytes(), result)))]
pub fn valid_runtime_image(value: &str) -> bool {
    let bytes = value.as_bytes();
    // A nonempty repository name, the eight-byte scheme marker and 64 hex digits.
    if bytes.len() < 73 || bytes.len() > 2_120 {
        return false;
    }
    let name_len = bytes.len() - 72;
    if bytes[name_len] != b'@'
        || bytes[name_len + 1] != b's'
        || bytes[name_len + 2] != b'h'
        || bytes[name_len + 3] != b'a'
        || bytes[name_len + 4] != b'2'
        || bytes[name_len + 5] != b'5'
        || bytes[name_len + 6] != b'6'
        || bytes[name_len + 7] != b':'
        || !bytes[0].is_ascii_alphanumeric()
        || !bytes[name_len - 1].is_ascii_alphanumeric()
    {
        return false;
    }

    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let marker = seq![b'@', b's', b'h', b'a', b'2', b'5', b'6', b':'];
        let actual = bytes@.subrange(name_len as int, name_len as int + 8);
        assert(actual =~= marker) by {
            assert forall|i: int| 0 <= i < 8 implies actual[i] == marker[i] by {
                assert(i == 0 || i == 1 || i == 2 || i == 3 || i == 4 || i == 5 || i == 6 || i == 7);
            }
        }
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 1 <= name_len <= 2048,
            bytes@ == value.spec_bytes(),
            name_len + 72 == bytes.len(),
            index <= name_len,
            runtime_image_header(bytes@, name_len as int),
            forall|i: int| 0 <= i < index ==> image_name_byte(#[trigger] bytes@[i]),
            forall|i: int| 0 < i < index && #[trigger] bytes@[i] == b'/' ==> bytes@[i - 1] != b'/',
        decreases name_len - index,
    ))]
    while index < name_len {
        let byte = bytes[index];
        if !byte.is_ascii_alphanumeric() && !matches!(byte, b'.' | b'_' | b'-' | b'/' | b':') {
            return false;
        }
        if byte == b'/' && index != 0 && bytes[index - 1] == b'/' {
            return false;
        }
        index += 1;
    }

    let mut index = name_len + 8;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 1 <= name_len <= 2048,
            bytes@ == value.spec_bytes(),
            name_len + 72 == bytes.len(),
            name_len + 8 <= index <= bytes.len(),
            runtime_image_header(bytes@, name_len as int),
            forall|i: int| 0 <= i < name_len ==> image_name_byte(#[trigger] bytes@[i]),
            forall|i: int| 0 < i < name_len && #[trigger] bytes@[i] == b'/' ==> bytes@[i - 1] != b'/',
            forall|i: int| name_len + 8 <= i < index ==> lowercase_hex(#[trigger] bytes@[i]),
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !byte.is_ascii_digit() && !matches!(byte, b'a'..=b'f') {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_name_rule(bytes@, result)))]
pub fn workspace_name(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > 64 || !bytes[0].is_ascii_alphanumeric() {
        return false;
    }
    let mut index = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 1 <= index <= bytes.len() <= 64,
            alphanumeric(bytes@[0]),
            forall|i: int| 0 < i < index ==> workspace_name_byte(#[trigger] bytes@[i]),
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !byte.is_ascii_alphanumeric() && byte != b'.' && byte != b'_' && byte != b'-' {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ModelConnection {
    Managed,
    LegacyManaged,
    Subscription,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures model_connection_rule(own_credentials, managed_grant, legacy_grant, result)))]
pub fn model_connection(
    own_credentials: bool,
    managed_grant: bool,
    legacy_grant: bool,
) -> ModelConnection {
    if own_credentials {
        ModelConnection::Subscription
    } else if legacy_grant && !managed_grant {
        ModelConnection::LegacyManaged
    } else {
        ModelConnection::Managed
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AgentContentRefusal {
    Model,
    SkillCount,
    SystemPrompt,
    SkillIdentity,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_content_rule(blank_model, skill_count, prompt_bytes, empty_identity, result)))]
pub fn agent_content_refusal(
    blank_model: bool,
    skill_count: usize,
    prompt_bytes: usize,
    empty_identity: bool,
) -> Option<AgentContentRefusal> {
    use AgentContentRefusal::*;
    if blank_model {
        Some(Model)
    } else if skill_count > 32 {
        Some(SkillCount)
    } else if prompt_bytes > 32 * 1024 {
        Some(SystemPrompt)
    } else if empty_identity {
        Some(SkillIdentity)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SandboxBounds {
    pub min_cpu_millis: u32,
    pub max_cpu_millis: u32,
    pub min_memory_mib: u32,
    pub max_memory_mib: u32,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SandboxCapacity {
    pub cpu_millis: u32,
    pub memory_mib: u32,
    pub image_valid: bool,
    pub max_workspaces: u8,
    pub max_agents: u8,
    pub workspace_profiles: usize,
    pub has_unpublished_reference: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SandboxCapacityRefusal {
    Cpu,
    Memory,
    RuntimeImage,
    WorkspaceLimit,
    AgentLimit,
    WorkspaceReference,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_capacity_rule(bounds, capacity, result)))]
pub fn sandbox_capacity_refusal(
    bounds: SandboxBounds,
    capacity: SandboxCapacity,
) -> Option<SandboxCapacityRefusal> {
    use SandboxCapacityRefusal::*;
    if capacity.cpu_millis < bounds.min_cpu_millis || capacity.cpu_millis > bounds.max_cpu_millis {
        Some(Cpu)
    } else if capacity.memory_mib < bounds.min_memory_mib
        || capacity.memory_mib > bounds.max_memory_mib
    {
        Some(Memory)
    } else if !capacity.image_valid {
        Some(RuntimeImage)
    } else if capacity.max_workspaces == 0 || capacity.max_workspaces > 16 {
        Some(WorkspaceLimit)
    } else if capacity.max_agents == 0 || capacity.max_agents > 16 {
        Some(AgentLimit)
    } else if capacity.workspace_profiles > usize::from(capacity.max_workspaces)
        || capacity.has_unpublished_reference
    {
        Some(WorkspaceReference)
    } else {
        None
    }
}

/// Check the count before returning the first command refusal in input order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires profile_command_checks_defined(commands, maximum, validate),
    ensures profile_command_batch_rule(commands, maximum, too_many, invalid, validate, result),
))]
pub fn require_profile_command_batch<'a, T, E>(
    commands: &'a [T],
    maximum: usize,
    too_many: E,
    invalid: E,
    validate: impl Fn(&'a T) -> bool,
) -> Result<(), E> {
    if commands.len() > maximum {
        return Err(too_many);
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= commands.len(), commands.len() <= maximum,
            profile_command_checks_defined(commands, maximum, validate),
            forall|i: int| 0 <= i < index
                ==> #[trigger] validate.ensures((&commands@[i],), true),
        decreases commands.len() - index,
    ))]
    while index < commands.len() {
        if !validate(&commands[index]) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(validate.ensures((&commands@[index as int],), false));
            }
            return Err(invalid);
        }
        index += 1;
    }
    Ok(())
}

/// Classify the original bytes before looking for a complete multiline declaration.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires profile_heredoc_observation_defined(bytes, has_heredoc),
    ensures profile_raw_command_rule(bytes, has_heredoc, refusal, result),
))]
pub fn require_raw_profile_command<E>(
    bytes: &[u8],
    has_heredoc: impl FnOnce() -> bool,
    refusal: E,
) -> Result<(), E> {
    let kind = classify_profile_command(bytes);
    let complete_heredoc = matches!(kind, Some(ProfileCommandKind::Multiline)) && has_heredoc();
    require_profile_command(kind, complete_heredoc, refusal)
}
