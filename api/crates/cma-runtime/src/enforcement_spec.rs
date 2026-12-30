use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
    pub open spec fn matches_at(value: Seq<u8>, expected: Seq<u8>, start: int) -> bool {
        0 <= start <= value.len() - expected.len()
            && (forall|i: int| 0 <= i < expected.len() ==> #[trigger] value[start + i] == expected[i])
    }

    pub open spec fn same_bytes(left: Seq<u8>, right: Seq<u8>) -> bool {
        left.len() == right.len() && matches_at(left, right, 0)
    }

    pub open spec fn bytes_at_rule(value: Seq<u8>, expected: Seq<u8>, start: int, result: bool) -> bool {
        result <==> matches_at(value, expected, start)
    }

    pub open spec fn slash_child(path: Seq<u8>, base: Seq<u8>) -> bool {
        path.len() > base.len() && path[base.len() as int] == b'/' && matches_at(path, base, 0)
    }

    pub open spec fn protected_path_rule(path: Seq<u8>, protected: Seq<u8>, remove: bool, result: bool) -> bool {
        result <==> same_bytes(path, protected) || slash_child(path, protected)
            || (remove && (path.len() == 0 || slash_child(protected, path)))
    }

    pub open spec fn boot_digit(byte: u8) -> bool {
        48 <= byte <= 57 || 65 <= byte <= 70 || 97 <= byte <= 102
    }

    pub open spec fn identity_control(value: Seq<char>, end: int) -> bool {
        exists|i:int| 0 <= i < end && ((#[trigger] value[i]) as u32 <= 31 || 127 <= value[i] as u32 <= 159)
    }

    pub open spec fn identity_scan(value: Seq<char>, remaining: Seq<char>, invalid: bool) -> bool {
        let consumed = value.len() - remaining.len();
        &&& 0 <= consumed <= value.len()
        &&& remaining =~= value.skip(consumed)
        &&& invalid == identity_control(value, consumed)
    }

    pub open spec fn file_identity_rule(sandbox: &str, configured: &[u8], generation: u64, configured_generation: u64, boot: &[u8], result: bool) -> bool {
        result <==> 0 < generation && generation == configured_generation
            && 1 <= sandbox.spec_bytes().len() <= 256 && same_bytes(sandbox.spec_bytes(), configured@)
            && !identity_control(sandbox@, sandbox@.len() as int) && boot@.len() == 32
            && (forall|i:int| 0 <= i < 32 ==> boot_digit(#[trigger] boot@[i]))
    }

    pub open spec fn removal_budget_rule(remaining: usize, depth: usize, result: Option<usize>) -> bool {
        &&& (result.is_none() <==> remaining == 0 || depth > 64)
        &&& (forall|left: usize| result == Some(left) ==> left + 1 == remaining)
    }

    pub open spec fn shared_file_read_rule(retained: bool, runtime_private: bool, provider_paths: Seq<&[u8]>, path: Seq<u8>, result: bool) -> bool {
        result <==> retained && !runtime_private && !scope_refuses(false, provider_paths, path, false)
    }

    pub open spec fn preserve_mode_rule(value: Option<&[u8]>, result: Result<bool, ()>) -> bool {
        let enabled = match value {
            Some(text) => (text@.len() == 1 && text@[0] == 49) || same_bytes(text@, b"true"@),
            None => false,
        };
        let disabled = match value {
            Some(text) => (text@.len() == 1 && text@[0] == 48) || same_bytes(text@, b"false"@),
            None => true,
        };
        &&& (result == Ok(true) <==> enabled)
        &&& (result == Ok(false) <==> disabled)
        &&& (result == Err(()) <==> !enabled && !disabled)
    }

    pub open spec fn response_contains_rule(pending: Seq<u8>, credential: Seq<u8>, result: bool) -> bool {
        result <==> credential.len() != 0 && exists|i: int| #[trigger] matches_at(pending, credential, i)
    }

    pub open spec fn response_release_rule(pending: usize, credential: usize, ended: bool, released: usize) -> bool {
        &&& released <= pending
        &&& (ended || credential == 0 ==> released == pending)
        &&& (!ended && credential > 0 ==>
            pending - released == if pending < credential - 1 { pending as int } else { credential - 1 })
    }

    pub open spec fn lex_greater_at(next: Seq<u8>, prior: Seq<u8>, index: int) -> bool {
        0 <= index < next.len() && index < prior.len()
            && next[index] > prior[index]
            && (forall|j: int| 0 <= j < index ==> #[trigger] next[j] == prior[j])
    }

    pub open spec fn generation_order_rule(next: Seq<u8>, prior: Seq<u8>, result: bool) -> bool {
        result <==> (next.len() >= prior.len() && matches_at(next, prior, 0))
            || (exists|i: int| #[trigger] lex_greater_at(next, prior, i))
    }

    pub open spec fn receiver_reexecution_rule(sandbox: bool, action: Seq<u8>, accepted: u64, current: u64, prior: (&[u8], Option<&str>), next: (&[u8], Option<&str>), result: bool) -> bool {
        result <==> sandbox && accepted > current
            && prior.1.is_some() && next.1.is_some()
            && !same_bytes(prior.1.unwrap().spec_bytes(), next.1.unwrap().spec_bytes())
            && generation_order_rule(next.0@, prior.0@, true)
            && (same_bytes(action, b"bootstrap"@)
                || same_bytes(action, b"restore_and_reopen_batch"@))
    }

    pub open spec fn rebound_state_rule(state: i64, result: Option<i64>) -> bool {
        &&& (result.is_none() <==> state == 4)
        &&& (result == Some(1) <==> state == 1)
        &&& (result == Some(0) <==> state != 4 && state != 1)
    }

    pub open spec fn receiver_update_rule(
        scope: &str, operation: &str, binding: (&[u8], Option<&str>), state: i64,
        result: Option<ReceiverUpdate>,
    ) -> bool {
        &&& (result.is_none() <==> state == 4)
        &&& (result.is_some() ==> {
            let row = result.unwrap();
            &&& row.scope == scope
            &&& row.operation == operation
            &&& row.generation@ == binding.0@
            &&& row.boot_id == binding.1
            &&& (row.state == 1 <==> state == 1)
            &&& (row.state == 0 <==> state != 1)
            &&& row.terminal_rank.is_none()
            &&& row.outcome.is_none()
        })
    }

    pub open spec fn generation_reclaim_rule(requested: u64, stored: u64, result: GenerationReclaim) -> bool {
        &&& (result == GenerationReclaim::Refuse <==> requested < stored)
        &&& (result == GenerationReclaim::Keep <==> requested == stored)
        &&& (result == GenerationReclaim::Advance <==> requested > stored)
    }

    pub open spec fn installation_authority_rule(evidence: InstallationEvidence, restore: Option<(&[u8], bool)>, result: Result<bool, ()>) -> bool {
        let original = restore.is_none() && evidence is Completed;
        let inherited = match (evidence, restore) {
            (InstallationEvidence::Inherited(digest), Some((expected, _))) => same_bytes(digest@, expected@),
            _ => false,
        };
        &&& (result.is_err() <==> restore.is_some() && !inherited)
        &&& (result == Ok(true) <==> original || (inherited && restore.unwrap().1))
        &&& (result == Ok(false) <==> (!original && restore.is_none()) || (inherited && !restore.unwrap().1))
    }

    pub open spec fn restart_history_rule(ages: Seq<u64>, result: Option<usize>) -> bool {
        &&& (result.is_none() <==> ages.len() >= 5)
        &&& (forall|prefix: usize| result == Some(prefix) ==> prefix <= ages.len()
            && (forall|i: int| 0 <= i < prefix ==> #[trigger] ages[i] >= 600)
            && (prefix < ages.len() ==> ages[prefix as int] < 600))
    }

    pub open spec fn forbidden_git_scalar(scalar: char) -> bool {
        let value = scalar as u32;
        value <= 32 || value == 127 || value == 133 || value == 160 || value == 5760
            || 8192 <= value <= 8202 || 8232 <= value <= 8233
            || value == 8239 || value == 8287 || value == 12288
    }

    pub open spec fn forbidden_selector(value: Seq<char>, end: int) -> bool {
        exists|i: int| 0 <= i < end && forbidden_git_scalar(#[trigger] value[i])
    }

    pub open spec fn selector_scan(value: Seq<char>, remaining: Seq<char>, invalid: bool) -> bool {
        let consumed = value.len() - remaining.len();
        &&& 0 <= consumed <= value.len()
        &&& remaining =~= value.skip(consumed)
        &&& invalid == forbidden_selector(value, consumed)
    }

    pub open spec fn git_selector_rule(input: &str, result: bool) -> bool {
        let bytes = input.spec_bytes();
        result <==> 1 <= bytes.len() <= 255 && bytes[0] != b'-'
            && !forbidden_selector(input@, input@.len() as int)
    }
    pub open spec fn retained_helper_rule(path: Seq<u8>, result: bool) -> bool {
        result <==> same_bytes(path, b".codex/tmp/arg0"@)
            || (path.len() > 26
                && matches_at(path, b".cma/agents/"@, 0)
                && matches_at(path, b"/home/tmp/arg0"@, path.len() - 14)
                && (forall|i: int| 12 <= i < path.len() - 14 ==> crate::decisions::archive_slot_alphabet(#[trigger] path[i])))
    }

    pub open spec fn environment_name_byte(value: u8) -> bool {
        b'A' <= value <= b'Z' || b'a' <= value <= b'z' || b'0' <= value <= b'9' || value == b'_'
    }

    pub open spec fn agent_environment_rule(name: Seq<u8>, value: Seq<u8>, result: bool) -> bool {
        result <==> name.len() != 0
            && (forall|i: int| 0 <= i < name.len() ==> environment_name_byte(#[trigger] name[i]))
            && (forall|i: int| 0 <= i < value.len() ==> #[trigger] value[i] != 0)
    }

    pub open spec fn reserved_environment_rule(name: Seq<u8>, result: bool) -> bool {
        result <==> same_bytes(name, b"HOME"@) || same_bytes(name, b"PATH"@)
            || matches_at(name, b"CHRONO_"@, 0) || matches_at(name, b"NYXID_"@, 0)
    }

    pub open spec fn credential_metadata_rule(refusal: crate::decisions::CredentialRefusal, result: (&str, &str)) -> bool {
        use crate::decisions::CredentialRefusal;
        &&& (refusal == CredentialRefusal::InvalidOperation ==>
            result.0@ == "credential_operation_invalid"@ && result.1@ == "credential operation id is empty or too large"@)
        &&& (refusal == CredentialRefusal::GithubRouteUnavailable ==>
            result.0@ == "credential_github_route_unavailable"@ && result.1@ == "runtime does not have a GitHub credential proxy"@)
        &&& (refusal == CredentialRefusal::InstallationPending ==>
            result.0@ == "install_not_completed"@ && result.1@ == "credential cannot be installed before software installation completes"@)
    }

    pub open spec fn lower_hex_digit(value: u8) -> bool {
        b'0' <= value <= b'9' || b'a' <= value <= b'f'
    }

    pub open spec fn lowercase_hex(value: Seq<u8>, length: int) -> bool {
        value.len() == length
            && (forall|i: int| 0 <= i < length ==> lower_hex_digit(#[trigger] value[i]))
    }

    pub open spec fn lower_hex_rule(value: Seq<u8>, length: usize, result: bool) -> bool {
        result <==> lowercase_hex(value, length as int)
    }

    pub open spec fn command_receipt_rule(position: usize, index: u32, exit_code: i32, stdout: Seq<u8>, stderr: Seq<u8>, result: bool) -> bool {
        result <==> index as int <= position as int
            && (index == position || index == u32::MAX)
            && exit_code == 0 && lowercase_hex(stdout, 64) && lowercase_hex(stderr, 64)
    }

    pub open spec fn fence_value(bytes: Seq<u8>) -> int {
        bytes[0] * 0x100000000000000int + bytes[1] * 0x1000000000000int
            + bytes[2] * 0x10000000000int + bytes[3] * 0x100000000int
            + bytes[4] * 0x1000000int + bytes[5] * 0x10000int
            + bytes[6] * 0x100int + bytes[7]
    }

    pub open spec fn fence_encoding_rule(fence: u64, result: Seq<u8>) -> bool {
        result.len() == 8 && fence_value(result) == fence
    }

    pub open spec fn fence_decoding_rule(bytes: Seq<u8>, result: Option<u64>) -> bool {
        &&& (result.is_some() <==> bytes.len() == 8 && fence_value(bytes) > 0)
        &&& (result.is_some() ==> result.unwrap() == fence_value(bytes))
    }

    pub open spec fn failure_code_byte(byte: u8) -> bool {
        b'a' <= byte <= b'z' || b'0' <= byte <= b'9' || byte == b'_'
    }

    pub open spec fn failure_detail_char(character: char) -> bool {
        character == '\n' || character == '\t'
            || !(character as u32 <= 31 || 127 <= character as u32 <= 159)
    }

    pub open spec fn invalid_failure_detail(detail: Seq<char>, end: int) -> bool {
        exists|i: int| 0 <= i < end && !failure_detail_char(#[trigger] detail[i])
    }

    pub open spec fn detail_scan(detail: Seq<char>, remaining: Seq<char>, count: usize, invalid: bool) -> bool {
        let consumed = detail.len() - remaining.len();
        &&& 0 <= consumed <= detail.len()
        &&& remaining =~= detail.skip(consumed)
        &&& count == consumed
        &&& invalid == invalid_failure_detail(detail, consumed)
    }

    pub open spec fn terminal_failure_rule(code: Seq<u8>, detail: &str, retryable: bool, result: bool) -> bool {
        result <==> !retryable && 1 <= code.len() <= 128 && 1 <= detail@.len() <= 1024
            && (forall|i: int| 0 <= i < code.len() ==> failure_code_byte(#[trigger] code[i]))
            && !invalid_failure_detail(detail@, detail@.len() as int)
    }

    pub open spec fn guarded_chunk_rule(pending: Seq<u8>, credential: Seq<u8>, ended: bool, result: Option<usize>) -> bool {
        let reflected = credential.len() != 0 && exists|i: int| #[trigger] matches_at(pending, credential, i);
        &&& (result.is_none() <==> reflected)
        &&& (result.is_some() ==>
            response_release_rule(pending.len() as usize, credential.len() as usize, ended, result.unwrap()))
        // Every possible match starting in the released prefix was wholly present in this scan.
        &&& (result.is_some() && !ended && credential.len() > 0 ==>
            result.unwrap() == 0 || result.unwrap() - 1 + credential.len() <= pending.len())
    }

    pub open spec fn exact_bytes_rule(value: Seq<u8>, expected: Seq<u8>, result: bool) -> bool {
        result <==> same_bytes(value, expected)
    }

    pub open spec fn proxy_header_rule(name: Seq<u8>, result: (bool, bool)) -> bool {
        let hop = same_bytes(name, b"connection"@)
            || same_bytes(name, b"proxy-authenticate"@) || same_bytes(name, b"proxy-authorization"@)
            || same_bytes(name, b"te"@) || same_bytes(name, b"trailer"@)
            || same_bytes(name, b"transfer-encoding"@) || same_bytes(name, b"upgrade"@);
        &&& (result.1 <==> hop || same_bytes(name, b"keep-alive"@))
        &&& (result.0 <==> hop
            || same_bytes(name, b"authorization"@) || same_bytes(name, b"open-sandbox-api-key"@)
            || same_bytes(name, b"host"@) || same_bytes(name, b"content-length"@)
            || same_bytes(name, b"accept-encoding"@))
    }

    pub open spec fn proxy_content_encoding_rule(value: Option<&[u8]>, result: bool) -> bool {
        result <==> value.is_some() && !same_bytes(value.unwrap()@, b"identity"@)
    }

    pub open spec fn ledger_replay_rule(stored: ReplayIdentity, offered: ReplayIdentity, parents_match: bool, result: ReplayAdmission) -> bool {
        let same = same_bytes(stored.scope@, offered.scope@)
            && same_bytes(stored.action@, offered.action@)
            && same_bytes(stored.origin@, offered.origin@)
            && same_bytes(stored.fingerprint@, offered.fingerprint@)
            && stored.descendants == offered.descendants;
        &&& (result == ReplayAdmission::Mismatch <==> !same)
        &&& (result == ReplayAdmission::Superseded <==> same && !parents_match)
        &&& (result == ReplayAdmission::Current <==> same && parents_match)
    }

    pub open spec fn bad_provider_byte(name: Seq<u8>, i: int) -> bool {
        ||| i == 0 && name[i] == 46 && (name.len() == 1 || name[1] == 47)
        ||| (i == 0 || name[i-1] == 47) && i + 1 < name.len()
            && name[i] == 46 && name[i+1] == 46 && (i + 2 == name.len() || name[i+2] == 47)
    }

    pub open spec fn provider_path_rule(name: Seq<u8>, result: bool) -> bool {
        result <==> 1 <= name.len() <= 1024 && name[0] != 47
            && (forall|i:int| 0 <= i < name.len() ==> #[trigger] name[i] != 0 && name[i] != 92)
            && !(exists|i:int| 0 <= i < name.len() && bad_provider_byte(name,i))
    }

    pub open spec fn provider_exclusion_blocks(exclusion: &[u8], path: Seq<u8>, remove: bool) -> bool {
        let bytes = exclusion@;
        !provider_path_rule(bytes, true) || protected_path_rule(path, bytes, remove, true)
    }

    pub open spec fn scope_refuses(owner: bool, providers: Seq<&[u8]>, path: Seq<u8>, remove: bool) -> bool {
        !owner && (protected_path_rule(path, b".cma"@, remove, true)
            || protected_path_rule(path, b"cma/.cma"@, remove, true)
            || exists|i: int| 0 <= i < providers.len() && provider_exclusion_blocks(#[trigger] providers[i], path, remove))
    }

    pub open spec fn file_scope_rule(runtime_private: bool, owner: bool, providers: Seq<&[u8]>, path: Seq<u8>, remove: bool, result: FileScope) -> bool {
        let unshared = scope_refuses(owner, providers, path, remove);
        &&& (result == FileScope::PrivateState <==> runtime_private)
        &&& (result == FileScope::Unshared <==> !runtime_private && unshared)
        &&& (result == FileScope::Allow <==> !runtime_private && !unshared)
    }

    pub open spec fn checkpoint_payload_rule(offset: u64, length: u64, limit: u64, result: Result<u64, PayloadRefusal>) -> bool {
        let end = offset as int + length as int;
        &&& (result == Err(PayloadRefusal::Overflow) <==> end > u64::MAX)
        &&& (result == Err(PayloadRefusal::Limit) <==> limit < end <= u64::MAX)
        &&& (result.is_ok() <==> end <= limit)
        &&& (result.is_ok() ==> result.unwrap() == end)
    }

    pub open spec fn platform_service_rule(selector: Seq<u8>, named: bool, slug: Seq<u8>, service: Seq<u8>, catalog: Option<&[u8]>, result: bool) -> bool {
        result <==> (named && same_bytes(selector, slug))
            || (!named && (same_bytes(selector, service)
                || (catalog.is_some() && same_bytes(selector, catalog.unwrap()@))))
    }

    pub open spec fn unique_service_rule<T>(first: Option<T>, second: Option<T>, result: Option<T>) -> bool {
        &&& (second.is_some() ==> result.is_none())
        &&& (second.is_none() ==> result == first)
    }

    pub open spec fn ledger_binding_rule(generation: Seq<u8>, boot: Option<&str>, result: Option<([u8; 8], Option<&str>)>) -> bool {
        &&& (result.is_none() <==> boot.is_some() && !lowercase_hex(boot.unwrap().spec_bytes(), 32))
        &&& (boot.is_none() ==> result.is_some() && result.unwrap().0@ =~= seq![0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8]
            && result.unwrap().1.is_none())
        &&& (boot.is_some() && result.is_some() ==> result.unwrap().0@ == generation && result.unwrap().1 == boot)
    }

    pub open spec fn ownership_session_rule(bound: bool, required: bool, revisions_equal: bool, retired: bool, exact_owner: bool, live: bool, result: bool) -> bool {
        result <==> (!bound && !required && revisions_equal) || (bound && required && !retired && exact_owner && live)
    }

    pub open spec fn initial_generation_rule(generation: u64, result: bool) -> bool {
        result <==> generation == 1
    }

    pub open spec fn bootstrap_receipt_rule(operation_length: usize, blank: bool, control: bool, request: Seq<u8>, restore: Seq<u8>, inherited: bool, result: bool) -> bool {
        result <==> inherited && !blank && !control && operation_length <= 256
            && lowercase_hex(request, 64) && lowercase_hex(restore, 64)
    }

    pub open spec fn receiver_reserve_rule<E>(update: ReceiverUpdate, reserve: Result<(), E>, result: Result<ReceiverUpdate, E>) -> bool {
        &&& (reserve.is_ok() ==> result == Ok(update))
        &&& (match reserve { Err(reason) => result == Err(reason), Ok(()) => true })
    }

    pub open spec fn file_security_rule(before: FileSecurity, after: FileSecurity, result: bool) -> bool {
        result <==> before == after
    }

    pub open spec fn file_observation_rule(disk: FileObservation, retained: FileObservation, result: bool) -> bool {
        result <==> disk == retained
    }

    pub open spec fn acl_absence_rule(size: isize, errno: Option<i32>, enodata: i32, result: bool) -> bool {
        &&& (result ==> size < 0 && errno == Some(enodata))
        &&& (!result ==> size >= 0 || errno != Some(enodata))
    }
}
