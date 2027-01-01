use cma_sandbox_domain::profiles::{heredoc::*, rules::*};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_profile_command_kind(bytes: &[u8]) {
    let plain_bytes: &[u8] = &[b'x'; 1];
    assert(plain_bytes@ =~= seq![b'x']);
    let plain = classify_profile_command(plain_bytes);
    assert(plain == Some(ProfileCommandKind::SingleLine)); // checks profile_command_kind_rule with profile_snapshot_client::check_profile_command_kind in profile_commands_preserve_byte_and_heredoc_boundaries
    let multiline_bytes: &[u8] = &[b'\n'; 1];
    assert(multiline_bytes@ =~= seq![b'\n']);
    assert(multiline_bytes@[0] == b'\n');
    assert(forall|i: int| 0 <= i < multiline_bytes@.len() ==> #[trigger] multiline_bytes@[i] != 0);
    assert(exists|i: int| 0 <= i < multiline_bytes@.len() && #[trigger] multiline_bytes@[i] == b'\n');
    let multiline = classify_profile_command(multiline_bytes);
    assert(multiline == Some(ProfileCommandKind::Multiline));
    let nul_bytes: &[u8] = &[0u8; 1];
    assert(nul_bytes@ =~= seq![0u8]);
    assert(nul_bytes@[0] == 0);
    let with_nul = classify_profile_command(nul_bytes);
    assert(with_nul is None);
    let result = classify_profile_command(bytes);
    assert(result is Some ==> 0 < bytes@.len() <= 4096);
    assert(result is Some ==> forall|i: int| 0 <= i < bytes@.len() ==> #[trigger] bytes@[i] != 0);
    assert(result == Some(ProfileCommandKind::Multiline) ==>
        exists|i: int| 0 <= i < bytes@.len() && #[trigger] bytes@[i] == b'\n');
}

pub fn check_profile_command_admission(kind: Option<ProfileCommandKind>, complete: bool) {
    let unclosed = require_profile_command(Some(ProfileCommandKind::Multiline), false, 8u8);
    assert(unclosed == Err(8)); // checks profile_command_admission_rule with profile_snapshot_client::check_profile_command_admission in profile_commands_preserve_byte_and_heredoc_boundaries
    let closed = require_profile_command(Some(ProfileCommandKind::Multiline), true, 8u8);
    assert(closed == Ok(()));
    let single = require_profile_command(Some(ProfileCommandKind::SingleLine), false, 8u8);
    assert(single == Ok(()));
    let invalid = require_profile_command(None, true, 8u8);
    assert(invalid == Err(8));
    let result = require_profile_command(kind, complete, 8u8);
    assert(kind is None ==> result == Err(8));
    assert(kind == Some(ProfileCommandKind::Multiline) ==> (result == Ok(())) == complete);
}

pub fn check_profile_command_batch() {
    let mixed: &[u8] = &[0, 3, 4];
    let validate = |command: &u8| -> (result: bool)
        ensures result == (*command == 0)
    {
        *command == 0
    };
    let over_limit = require_profile_command_batch(mixed, 2, 9u8, 3, validate);
    assert(over_limit == Err(9)); // checks profile_command_batch_rule with profile_snapshot_client::check_profile_command_batch in profile_snapshot_boundary::profile_command_count_precedes_command_refusal
    let first_error = require_profile_command_batch(mixed, 4, 9u8, 3, validate);
    assert(mixed@[1] == 3);
    assert(!validate.ensures((&mixed@[1],), true));
    assert(first_error == Err(3));
}

pub fn check_heredoc_marker(line: &[u8]) {
    let markers: &[u8] = &[b'<'; 3];
    assert(markers@ =~= seq![b'<', b'<', b'<']);
    assert(markers@[0] == b'<' && markers@[1] == b'<' && markers@[2] == b'<');
    let first = first_heredoc_marker(markers);
    assert(first == Some(0)); // checks heredoc_marker_rule with profile_snapshot_client::check_heredoc_marker in profile_commands_preserve_byte_and_heredoc_boundaries
    let empty: &[u8] = &[];
    let missing = first_heredoc_marker(empty);
    assert(missing is None);
    let marker = first_heredoc_marker(line);
    assert(marker is Some ==> marker->Some_0 as int + 1 < line@.len());
    assert(marker is Some ==> line@[marker->Some_0 as int] == b'<'
        && line@[marker->Some_0 as int + 1] == b'<');
}

pub fn check_heredoc_delimiter_bounds(token: &[u8]) {
    let quoted: &[u8] = &[b'\'', b'X', b'\''];
    assert(quoted@ =~= seq![b'\'', b'X', b'\'']);
    assert(quoted@[0] == b'\'' && quoted@[2] == b'\'');
    let inner = heredoc_delimiter_bounds(quoted);
    assert(inner == (1, 2)); // checks heredoc_delimiter_bounds_rule with profile_snapshot_client::check_heredoc_delimiter_bounds in profile_commands_preserve_byte_and_heredoc_boundaries
    let lone: &[u8] = &[b'\''; 1];
    assert(lone@ =~= seq![b'\'']);
    let unchanged = heredoc_delimiter_bounds(lone);
    assert(unchanged == (0, 1));
    let bounds = heredoc_delimiter_bounds(token);
    assert(0 <= bounds.0 <= bounds.1 <= token@.len());
    assert(bounds.0 == 1 ==> token@[bounds.1 as int] == token@[0]);
}

pub fn check_heredoc_token_end(declaration: &[u8]) {
    let followed: &[u8] = &[b'A', b'\x0b', b'B', b'\t', b'C'];
    assert(followed@ =~= seq![b'A', b'\x0b', b'B', b'\t', b'C']);
    assert(followed@[0] == b'A' && followed@[1] == b'\x0b' && followed@[2] == b'B');
    assert(followed@[3] == b'\t' && followed@[4] == b'C');
    let token_end = heredoc_token_end(followed);
    assert(token_end == 3); // checks heredoc_token_end_rule with profile_snapshot_client::check_heredoc_token_end in profile_commands_preserve_byte_and_heredoc_boundaries
    let empty: &[u8] = &[];
    let empty_end = heredoc_token_end(empty);
    assert(empty_end == 0);
    let end = heredoc_token_end(declaration);
    assert(end <= declaration@.len());
    let ghost next = declaration@[end as int];
    assert(end < declaration@.len() ==>
        next == b' ' || next == b'\t' || next == b'\n' || next == b'\x0c' || next == b'\r');
}

pub fn check_heredoc_terminator(line: &[u8], delimiter: &[u8], strip_tabs: bool) {
    let tabbed: &[u8] = &[b'\t', b'X'];
    let token: &[u8] = &[b'X'; 1];
    assert(tabbed@ =~= seq![b'\t', b'X']);
    assert(token@ =~= seq![b'X']);
    assert(tabbed@[0] == b'\t' && tabbed@[1] == b'X' && token@[0] == b'X');
    let plain = matches_heredoc_terminator(tabbed, token, false);
    assert(!plain); // checks heredoc_terminator_rule with profile_snapshot_client::check_heredoc_terminator in profile_commands_preserve_byte_and_heredoc_boundaries
    let indented = matches_heredoc_terminator(tabbed, token, true);
    assert(indented);
    let result = matches_heredoc_terminator(line, delimiter, strip_tabs);
    assert(result ==> 0 < delimiter@.len() <= line@.len());
    assert(result && !strip_tabs ==> delimiter@.len() == line@.len());
}

pub fn check_complete_heredoc_pair(lines: &[HeredocLine<'_>]) {
    let token: &[u8] = &[b'X'; 1];
    let marker: &[u8] = &[b'<'; 2];
    assert(token@ =~= seq![b'X']);
    let reversed: &[HeredocLine<'_>] = &[
        HeredocLine { text: token, declaration: None },
        HeredocLine { text: marker, declaration: Some((token, false)) },
    ];
    assert(reversed@.len() == 2 && reversed@[0].declaration is None);
    let no_following_line = contains_heredoc_pair(reversed);
    assert(!no_following_line); // checks complete_heredoc_rule with profile_snapshot_client::check_complete_heredoc_pair in profile_commands_preserve_byte_and_heredoc_boundaries
    let ordered: &[HeredocLine<'_>] = &[
        HeredocLine { text: marker, declaration: Some((token, false)) },
        HeredocLine { text: token, declaration: None },
    ];
    assert(ordered@.len() == 2 && ordered@[0].declaration == Some((token, false)));
    assert(ordered@[1].text == token && token@[0] == b'X');
    assert(complete_heredoc_pair(ordered@, 0, 1));
    let finished = contains_heredoc_pair(ordered);
    assert(finished);
    let result = contains_heredoc_pair(lines);
    assert(result ==> lines@.len() >= 2);
}

pub fn check_runtime_image_syntax(valid: &str, uppercase: &str, sample: &str)
    requires
        valid.spec_bytes() =~= seq![b'm', b'@', b's', b'h', b'a', b'2', b'5', b'6', b':']
            + Seq::new(64, |i: int| b'a'),
        uppercase.spec_bytes() =~= seq![b'm', b'@', b's', b'h', b'a', b'2', b'5', b'6', b':', b'A']
            + Seq::new(63, |i: int| b'a'),
{
    assert(uppercase.spec_bytes()[9] == b'A');
    let broken = valid_runtime_image(uppercase);
    assert(!broken); // checks runtime_image_rule with profile_snapshot_client::check_runtime_image_syntax in runtime_image_uses_a_repository_and_a_lowercase_sha256_digest
    let ghost bytes = valid.spec_bytes();
    assert(bytes.subrange(1,9) =~= seq![b'@', b's', b'h', b'a', b'2', b'5', b'6', b':']);
    assert(forall|i: int| 9 <= i < 73 ==> #[trigger] bytes[i] == b'a');
    let accepted = valid_runtime_image(valid);
    assert(accepted);
    let result = valid_runtime_image(sample);
    assert(result ==> 73 <= sample.spec_bytes().len() <= 2120);
    assert(result ==> forall|i: int| sample.spec_bytes().len() as int - 64 <= i < sample.spec_bytes().len() ==>
        b'0' <= #[trigger] sample.spec_bytes()[i] <= b'9' || b'a' <= sample.spec_bytes()[i] <= b'f');
}

pub fn check_workspace_name(bytes: &[u8]) {
    let actual = workspace_name(bytes);
    assert(actual == (1 <= bytes@.len() <= 64 && alphanumeric(bytes@[0]) && forall|i:int| 0 < i < bytes@.len() ==> workspace_name_byte(#[trigger] bytes@[i]))); // checks workspace_name_rule with profile_snapshot_client::check_workspace_name in workspace_name_requires_an_ascii_letter_or_digit_first
}

pub fn check_model_connection() {
    let both = model_connection(false, true, true);
    assert(both is Managed); // checks model_connection_rule with profile_snapshot_client::check_model_connection in existing_grants_preserve_the_legacy_model_connection_until_replaced
    let old = model_connection(false, false, true);
    assert(old is LegacyManaged);
    let separate = model_connection(true, true, true);
    assert(separate is Subscription);
}

pub fn check_agent_content() {
    let blank = agent_content_refusal(true, 33, 32_769, true);
    assert(blank is Some && blank->Some_0 is Model); // checks agent_content_rule with profile_snapshot_client::check_agent_content in agent_content_reports_the_first_invalid_field
    let too_many = agent_content_refusal(false, 33, 32_769, true);
    assert(too_many is Some && too_many->Some_0 is SkillCount);
    let valid = agent_content_refusal(false, 32, 32_768, false);
    assert(valid is None);
}

pub fn check_sandbox_capacity() {
    let bounds = SandboxBounds {
        min_cpu_millis: 100, max_cpu_millis: 8000, min_memory_mib: 128, max_memory_mib: 16384,
    };
    let refused = sandbox_capacity_refusal(bounds, SandboxCapacity {
        cpu_millis: 99, memory_mib: 16385, image_valid: false,
        max_workspaces: 0, max_agents: 17, workspace_profiles: 3, has_unpublished_reference: true,
    });
    assert(refused is Some && refused->Some_0 is Cpu); // checks sandbox_capacity_rule with profile_snapshot_client::check_sandbox_capacity in sandbox_capacity_reports_the_first_invalid_field
    let accepted = sandbox_capacity_refusal(SandboxBounds {
        min_cpu_millis: 100, max_cpu_millis: 8000, min_memory_mib: 128, max_memory_mib: 16384,
    }, SandboxCapacity {
        cpu_millis: 100, memory_mib: 16384, image_valid: true,
        max_workspaces: 1, max_agents: 16, workspace_profiles: 1, has_unpublished_reference: false,
    });
    assert(accepted is None);
}

pub fn check_profile_raw_command() {
    let empty: &[u8] = &[];
    let line: &[u8] = &[b'x'; 1];
    let newline: &[u8] = &[b'\n'; 1];
    let found = || -> (result: bool) ensures result { true };
    let missing = || -> (result: bool) ensures !result { false };
    let wrong = require_raw_profile_command(empty, found, 7u8);
    assert(empty@.len() == 0);
    assert(wrong == Err(7)); // checks profile_raw_command_rule with profile_snapshot_client::check_profile_raw_command in profile_snapshot_boundary::profile_commands_preserve_byte_and_heredoc_boundaries
    assert(line@ =~= seq![b'x']);
    assert(line@[0] == b'x');
    assert(forall|i: int| 0 <= i < line@.len() ==> #[trigger] line@[i] != 0);
    assert(forall|i: int| 0 <= i < line@.len() ==> #[trigger] line@[i] != b'\n');
    let plain = require_raw_profile_command(line, missing, 7u8);
    assert(!profile_command_kind_rule(line, None));
    assert(!profile_command_kind_rule(line, Some(ProfileCommandKind::Multiline)));
    assert(plain is Ok);
    assert(newline@ =~= seq![b'\n']);
    assert(newline@[0] == b'\n');
    assert(forall|i: int| 0 <= i < newline@.len() ==> #[trigger] newline@[i] != 0);
    assert(exists|i: int| 0 <= i < newline@.len() && #[trigger] newline@[i] == b'\n');
    let unclosed = require_raw_profile_command(newline, missing, 7u8);
    assert(unclosed is Err);
    assert(!found.ensures((), false));
    let closed = require_raw_profile_command(newline, found, 7u8);
    assert(!profile_command_kind_rule(newline, None));
    assert(closed is Ok);
}

pub fn check_heredoc_space_width() {
    let nbsp: &[u8] = &[0xc2, 0xa0];
    let width = heredoc_space_width(nbsp);
    assert(nbsp@ =~= seq![0xc2u8, 0xa0]);
    assert(width == 2); // checks heredoc_space_width_rule with profile_snapshot_client::check_heredoc_space_width in profile_snapshot_boundary::profile_heredoc_whitespace_matches_unicode
}

pub fn check_heredoc_space_end() {
    let command: &[u8] = &[b'\t', 0xc2, 0xa0, b'Q'];
    let offset = heredoc_space_end(command);
    assert(command@ =~= seq![b'\t', 0xc2u8, 0xa0, b'Q']);
    reveal_with_fuel(heredoc_trim_end, 4);
    assert(command@.skip(1) =~= seq![0xc2u8, 0xa0, b'Q']);
    assert(command@.skip(3) =~= seq![b'Q']);
    assert(offset == 3); // checks heredoc_space_end_rule with profile_snapshot_client::check_heredoc_space_end in profile_snapshot_boundary::profile_heredoc_whitespace_matches_unicode
}

pub fn check_heredoc_declaration() {
    let no_marker: &[u8] = &[b'Q'];
    let no_declaration = heredoc_declaration(no_marker);
    assert(no_marker@ =~= seq![b'Q']);
    assert(no_declaration is None); // checks heredoc_declaration_rule with profile_snapshot_client::check_heredoc_declaration in profile_snapshot_boundary::profile_commands_preserve_byte_and_heredoc_boundaries
}

pub fn check_heredoc_line() {
    let input: &[u8] = &[b'Q', b'\r', b'\n', b'R'];
    let (line, rest) = next_heredoc_line(input);
    assert(input@ =~= seq![b'Q', b'\r', b'\n', b'R']);
    assert(line@ == seq![b'Q'] && rest@ == seq![b'R']); // checks heredoc_line_rule with profile_snapshot_client::check_heredoc_line in profile_snapshot_boundary::profile_heredoc_lines_match_rust_lines
}

pub fn check_heredoc_command() {
    let empty: &[u8] = &[];
    let found = contains_complete_heredoc(empty);
    assert(empty@.len() == 0);
    assert(!found); // checks heredoc_command_rule with profile_snapshot_client::check_heredoc_command in profile_snapshot_boundary::profile_commands_preserve_byte_and_heredoc_boundaries
}

} // verus!
