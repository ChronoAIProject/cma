use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn profile_command_kind_rule(bytes: &[u8], result: Option<ProfileCommandKind>) -> bool {
    let valid_bytes = 1 <= bytes@.len() <= 4096
        && (forall|i: int| 0 <= i < bytes@.len() ==> #[trigger] bytes@[i] != 0);
    let has_newline = exists|i: int| 0 <= i < bytes@.len() && #[trigger] bytes@[i] == b'\n';
    match result {
        None => !valid_bytes,
        Some(ProfileCommandKind::SingleLine) => valid_bytes && !has_newline,
        Some(ProfileCommandKind::Multiline) => valid_bytes && has_newline,
    }
}

pub open spec fn profile_command_admission_rule<E>(
    kind: Option<ProfileCommandKind>, complete_heredoc: bool, refusal: E, result: Result<(), E>,
) -> bool {
    let accepted = kind == Some(ProfileCommandKind::SingleLine)
        || (kind == Some(ProfileCommandKind::Multiline) && complete_heredoc);
    (accepted ==> result == Ok(())) && (!accepted ==> result == Err(refusal))
}

pub open spec fn heredoc_marker_at(line: Seq<u8>, i: int) -> bool {
    line[i] == b'<' && line[i + 1] == b'<'
}

pub open spec fn heredoc_marker_rule(line: &[u8], result: Option<usize>) -> bool {
    match result {
        None => forall|i: int| 0 <= i && i + 1 < line@.len()
            ==> #[trigger] line@[i] != b'<' || line@[i + 1] != b'<',
        Some(index) => {
            &&& index as int + 1 < line@.len()
            &&& heredoc_marker_at(line@, index as int)
            &&& forall|i: int| 0 <= i < index ==> #[trigger] line@[i] != b'<' || line@[i + 1] != b'<'
        }
    }
}

pub open spec fn heredoc_delimiter_bounds_rule(token: &[u8], result: (usize, usize)) -> bool {
    let length = token@.len() as int;
    let quoted = 2 <= length && (token@[0] == b'\'' || token@[0] == b'"')
        && token@[0] == token@[length - 1];
    &&& 0 <= result.0 <= result.1 <= length
    &&& (quoted ==> result.0 == 1 && result.1 == length - 1)
    &&& (!quoted ==> result.0 == 0 && result.1 == length)
}

pub open spec fn heredoc_ascii_space(byte: u8) -> bool {
    byte == b' ' || byte == b'\t' || byte == b'\n' || byte == b'\x0c' || byte == b'\r'
}

pub open spec fn heredoc_token_end_rule(declaration: &[u8], result: usize) -> bool {
    &&& result <= declaration@.len()
    &&& result < declaration@.len() ==> heredoc_ascii_space(declaration@[result as int])
    &&& forall|i: int| 0 <= i < result ==> !heredoc_ascii_space(#[trigger] declaration@[i])
}

pub open spec fn heredoc_terminator_rule(
    line: &[u8], delimiter: &[u8], strip_tabs: bool, result: bool,
) -> bool {
    let prefix_len = line@.len() as int - delimiter@.len() as int;
    result <==> {
        &&& 0 < delimiter@.len() <= line@.len()
        &&& (!strip_tabs ==> prefix_len == 0)
        &&& (strip_tabs ==> delimiter@[0] != b'\t')
        &&& forall|i: int| 0 <= i < prefix_len ==> #[trigger] line@[i] == b'\t'
        &&& forall|i: int| 0 <= i < delimiter@.len()
                ==> line@[prefix_len + i] == #[trigger] delimiter@[i]
    }
}

pub open spec fn complete_heredoc_pair(lines: Seq<HeredocLine<'_>>, start: int, end: int) -> bool {
    match lines[start].declaration {
        None => false,
        Some((delimiter, strip_tabs)) =>
            heredoc_terminator_rule(lines[end].text, delimiter, strip_tabs, true),
    }
}

pub open spec fn complete_heredoc_rule(lines: &[HeredocLine<'_>], result: bool) -> bool {
    result <==> exists|start: int, end: int|
        0 <= start < end < lines@.len() && #[trigger] complete_heredoc_pair(lines@, start, end)
}

pub open spec fn image_name_byte(byte: u8) -> bool {
    alphanumeric(byte) || byte == b'.' || byte == b'_' || byte == b'-' || byte == b'/' || byte == b':'
}

pub open spec fn lowercase_hex(byte: u8) -> bool {
    (48 <= byte <= 57) || b'a' <= byte <= b'f'
}

pub open spec fn runtime_image_header(input: Seq<u8>, name_len: int) -> bool {
    &&& alphanumeric(input[0])
    &&& alphanumeric(input[name_len - 1])
    &&& input.subrange(name_len, name_len + 8) =~= seq![b'@', b's', b'h', b'a', b'2', b'5', b'6', b':']
}

pub open spec fn runtime_image_rule(input: Seq<u8>, result: bool) -> bool {
    let repository_end = input.len() as int - 72;
    result <==> {
        &&& 1 <= repository_end <= 2048
        &&& runtime_image_header(input, repository_end)
        &&& forall|i: int| 0 <= i < repository_end ==> image_name_byte(#[trigger] input[i])
        &&& forall|i: int| 0 < i < repository_end && #[trigger] input[i] == b'/' ==> input[i - 1] != b'/'
        &&& forall|i: int| repository_end + 8 <= i < input.len() ==> lowercase_hex(#[trigger] input[i])
    }
}

pub open spec fn alphanumeric(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122
}

pub open spec fn workspace_name_byte(byte: u8) -> bool {
    alphanumeric(byte) || byte == 45 || byte == 46 || byte == 95
}

pub open spec fn workspace_name_rule(bytes: Seq<u8>, result: bool) -> bool {
    result <==> 1 <= bytes.len() <= 64 && alphanumeric(bytes[0])
        && forall|i:int| 0 < i < bytes.len() ==> workspace_name_byte(#[trigger] bytes[i])
}

pub open spec fn model_connection_rule(
    own_credentials: bool, managed_grant: bool, legacy_grant: bool, result: ModelConnection,
) -> bool {
    match result {
        ModelConnection::Subscription => own_credentials,
        ModelConnection::Managed => !own_credentials && (managed_grant || !legacy_grant),
        ModelConnection::LegacyManaged => !own_credentials && !managed_grant && legacy_grant,
    }
}

pub open spec fn agent_content_rule(
    blank_model: bool, skill_count: usize, prompt_bytes: usize, empty_identity: bool,
    result: Option<AgentContentRefusal>,
) -> bool {
    let valid_count = skill_count <= 32;
    let valid_prompt = prompt_bytes <= 32_768;
    match result {
        Some(AgentContentRefusal::Model) => blank_model,
        Some(AgentContentRefusal::SkillCount) => !blank_model && !valid_count,
        Some(AgentContentRefusal::SystemPrompt) => !blank_model && valid_count && !valid_prompt,
        Some(AgentContentRefusal::SkillIdentity) =>
            !blank_model && valid_count && valid_prompt && empty_identity,
        None => !blank_model && valid_count && valid_prompt && !empty_identity,
    }
}

pub open spec fn sandbox_capacity_rule(
    bounds: SandboxBounds, capacity: SandboxCapacity, result: Option<SandboxCapacityRefusal>,
) -> bool {
    let cpu = bounds.min_cpu_millis <= capacity.cpu_millis <= bounds.max_cpu_millis;
    let memory = bounds.min_memory_mib <= capacity.memory_mib <= bounds.max_memory_mib;
    let workspace_limit = 1 <= capacity.max_workspaces <= 16;
    let agent_limit = 1 <= capacity.max_agents <= 16;
    let workspace_references = capacity.workspace_profiles <= capacity.max_workspaces
        && !capacity.has_unpublished_reference;
    let valid_resources = cpu && memory && capacity.image_valid;
    match result {
        Some(SandboxCapacityRefusal::Cpu) => !cpu,
        Some(SandboxCapacityRefusal::Memory) => cpu && !memory,
        Some(SandboxCapacityRefusal::RuntimeImage) => cpu && memory && !capacity.image_valid,
        Some(SandboxCapacityRefusal::WorkspaceLimit) => valid_resources && !workspace_limit,
        Some(SandboxCapacityRefusal::AgentLimit) => valid_resources && workspace_limit && !agent_limit,
        Some(SandboxCapacityRefusal::WorkspaceReference) =>
            valid_resources && workspace_limit && agent_limit && !workspace_references,
        None => valid_resources && workspace_limit && agent_limit && workspace_references,
    }
}

#[verifier::prophetic]
pub open spec fn profile_command_checks_defined<'a, T, Check: Fn(&'a T) -> bool>(
    commands: &'a [T], maximum: usize, validate: Check,
) -> bool {
    commands@.len() <= maximum ==> forall|i: int| 0 <= i < commands@.len()
        ==> {
            &&& #[trigger] validate.requires((&commands@[i],))
            &&& validate.ensures((&commands@[i],), true)
                != validate.ensures((&commands@[i],), false)
        }
}

#[verifier::prophetic]
pub open spec fn profile_command_batch_rule<'a, T, E, Check: Fn(&'a T) -> bool>(
    commands: &'a [T], maximum: usize, too_many: E, invalid: E,
    validate: Check, result: Result<(), E>,
) -> bool {
    let all_pass = forall|i: int| 0 <= i < commands@.len()
        ==> #[trigger] validate.ensures((&commands@[i],), true);
    if commands@.len() > maximum {
        result == Err(too_many)
    } else {
        match result {
            Ok(()) => all_pass,
            Err(error) => error == invalid && (exists|i: int| 0 <= i < commands@.len()
                && #[trigger] validate.ensures((&commands@[i],), false)
                && (forall|j: int| 0 <= j < i
                    ==> #[trigger] validate.ensures((&commands@[j],), true))),
        }
    }
}

#[verifier::prophetic]
pub open spec fn profile_heredoc_observation_defined<Observe: FnOnce() -> bool>(
    bytes: &[u8], has_heredoc: Observe,
) -> bool {
    profile_command_kind_rule(bytes, Some(ProfileCommandKind::Multiline))
        ==> (has_heredoc.requires(())
            && has_heredoc.ensures((), true) != has_heredoc.ensures((), false))
}

#[verifier::prophetic]
pub open spec fn profile_raw_command_rule<E, Observe: FnOnce() -> bool>(
    bytes: &[u8], has_heredoc: Observe, refusal: E, result: Result<(), E>,
) -> bool {
    let multiline = profile_command_kind_rule(bytes, Some(ProfileCommandKind::Multiline));
    match result {
        Ok(()) => profile_command_kind_rule(bytes, Some(ProfileCommandKind::SingleLine))
            || (multiline && has_heredoc.ensures((), true)),
        Err(error) => error == refusal && (profile_command_kind_rule(bytes, None)
            || (multiline && has_heredoc.ensures((), false))),
    }
}

}
