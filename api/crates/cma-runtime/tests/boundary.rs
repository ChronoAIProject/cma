#[path = "boundary/upstream_policy.rs"]
mod upstream_policy;
#[path = "boundary/filesystem_rules.rs"]
mod filesystem_rules;
#[path = "boundary/observed_owner.rs"]
mod observed_owner;

#[path = "boundary/checkpoint_layout.rs"]
mod checkpoint_layout;
#[path = "boundary/checkpoint_selection.rs"]
mod checkpoint_selection;
#[path = "boundary/mutation_subject.rs"]
mod mutation_subject;
#[path = "boundary/workspace_name.rs"]
mod workspace_name;
#[path = "boundary/serving_recovery.rs"]
mod serving_recovery;
use cma_runtime::decisions::{
    admit_owner, begin_ledger_entry, credential_plan, credential_request, restart_delay,
    restart_failure_expired, restart_healthy, revoke_owner, safe_component, stale_fence,
    CredentialRefusal, CredentialStep, LedgerBegin, Phase, RetryDelay, Revocation,
};

#[test]
fn owner_admission_contract() {
    assert!(admit_owner(None, 1, false, false));
    assert!(!admit_owner(Some(7), 6, true, false));
    assert!(!admit_owner(Some(7), 7, false, false));
    assert!(!admit_owner(Some(7), 7, true, true));
    assert!(admit_owner(Some(7), 7, true, false));
    assert!(admit_owner(Some(7), 8, false, true));
}

#[test]
fn owner_revocation_contract() {
    assert_eq!(revoke_owner(None, 7, false), Revocation::Record);
    assert_eq!(revoke_owner(Some(7), 6, false), Revocation::IgnoreObsolete);
    assert_eq!(
        revoke_owner(Some(7), 7, false),
        Revocation::RefuseConflictingOwner
    );
    assert_eq!(revoke_owner(Some(7), 7, true), Revocation::Record);
    assert_eq!(revoke_owner(Some(7), 8, false), Revocation::Record);
}

#[test]
fn fence_refusal_contract() {
    assert_eq!(stale_fence(7, 8), Some(8));
    assert_eq!(stale_fence(8, 8), None);
    assert_eq!(stale_fence(9, 8), None);
    assert_eq!(stale_fence(u64::MAX - 1, u64::MAX), Some(u64::MAX));
    assert_eq!(stale_fence(0, 0), None);
}

#[test]
fn ledger_begin_contract() {
    assert_eq!(begin_ledger_entry(0, false), LedgerBegin::Start);
    assert_eq!(begin_ledger_entry(1, false), LedgerBegin::Resume);
    for state in [2, 3, 4] {
        assert_eq!(begin_ledger_entry(state, true), LedgerBegin::Replay);
        assert_eq!(begin_ledger_entry(state, false), LedgerBegin::Invalid);
    }
    for (state, outcome) in [(-1, false), (0, true), (1, true), (5, true)] {
        assert_eq!(begin_ledger_entry(state, outcome), LedgerBegin::Invalid);
    }
}

#[test]
fn restart_window_contract() {
    assert!(!restart_failure_expired(599));
    assert!(restart_failure_expired(600));
    assert!(!restart_healthy(59));
    assert!(restart_healthy(60));
}

#[test]
fn restart_delay_contract() {
    assert_eq!(restart_delay(5, 1, true), None);
    assert_eq!(restart_delay(usize::MAX, 16, false), None);
    assert_eq!(
        restart_delay(4, 16, true),
        Some(RetryDelay {
            wait_seconds: 1,
            next_seconds: 2,
        })
    );
    assert_eq!(
        restart_delay(4, 16, false),
        Some(RetryDelay {
            wait_seconds: 16,
            next_seconds: 16,
        })
    );
}

#[test]
fn path_component_contract() {
    assert!(safe_component(b"Aa0.-_"));
    assert!(safe_component(&[b'x'; 64]));
    assert!(!safe_component(&[b'x'; 65]));
    for invalid in [
        b"".as_slice(),
        b".a",
        b"a/b",
        b"a\\b",
        b"a\0b",
        "é".as_bytes(),
    ] {
        assert!(!safe_component(invalid), "{invalid:?}");
    }
}

#[test]
fn credential_request_contract() {
    for length in [0, 257] {
        assert_eq!(
            credential_request(length, true, false),
            Err(CredentialRefusal::InvalidOperation)
        );
    }
    assert_eq!(
        credential_request(256, true, false),
        Err(CredentialRefusal::GithubRouteUnavailable)
    );
    assert_eq!(credential_request(256, false, false), Ok(()));
    assert_eq!(credential_request(1, true, true), Ok(()));
}

#[test]
fn credential_phase_contract() {
    assert_eq!(
        credential_plan(Phase::Provisioned),
        Err(CredentialRefusal::InstallationPending)
    );
    assert_eq!(
        credential_plan(Phase::Installed),
        Ok([
            Some(CredentialStep::BindProxies),
            Some(CredentialStep::Deliver),
            Some(CredentialStep::StartProxies),
            Some(CredentialStep::MarkCredentialed),
        ])
    );
    assert_eq!(
        credential_plan(Phase::Credentialed),
        Ok([Some(CredentialStep::Deliver), None, None, None])
    );
}

#[test]
fn session_supersession_contract() {
    use cma_runtime::decisions::supersedes_session;

    assert!(!supersedes_session(None, None, false, false));
    assert!(supersedes_session(Some(8), None, false, false));
    assert!(!supersedes_session(Some(8), Some(9), false, true));
    assert!(!supersedes_session(Some(8), Some(8), true, false));
    assert!(supersedes_session(Some(8), Some(8), true, true));
    assert!(supersedes_session(Some(8), Some(8), false, false));
    assert!(supersedes_session(Some(9), Some(8), false, false));
}

#[test]
fn announcement_contract() {
    use cma_runtime::decisions::advance_announcement;

    assert!(advance_announcement(None, 8, false, false, false));
    assert!(!advance_announcement(Some(8), 7, false, false, true));
    assert!(!advance_announcement(Some(8), 8, true, false, false));
    assert!(!advance_announcement(Some(8), 8, false, false, true));
    assert!(!advance_announcement(Some(8), 8, true, true, true));
    assert!(advance_announcement(Some(8), 8, true, false, true));
    assert!(advance_announcement(Some(8), 9, false, true, false));
}

#[test]
fn origin_fence_contract() {
    use cma_runtime::decisions::valid_origin_fence;

    assert!(!valid_origin_fence(0, 0));
    assert!(!valid_origin_fence(0, 7));
    assert!(valid_origin_fence(1, 7));
    assert!(valid_origin_fence(7, 7));
    assert!(!valid_origin_fence(8, 7));
    assert!(valid_origin_fence(u64::MAX, u64::MAX));
}

#[test]
fn relative_path_contract() {
    use cma_runtime::decisions::relative_path_bytes;

    assert!(relative_path_bytes("one/é".as_bytes()));
    assert!(relative_path_bytes(&[b'a'; 1024]));
    assert!(!relative_path_bytes(&[b'a'; 1025]));
    assert!(!relative_path_bytes(b""));
    assert!(!relative_path_bytes(&[b'a', 0, b'b']));
    assert!(!relative_path_bytes(&[b'a', 92, b'b']));
}

#[test]
fn recover_install_phase_contract() {
    use cma_runtime::decisions::recover_install_phase;

    assert_eq!(recover_install_phase(true, true), Some(Phase::Installed));
    assert_eq!(recover_install_phase(true, false), None);
    assert_eq!(recover_install_phase(false, true), Some(Phase::Provisioned));
    assert_eq!(
        recover_install_phase(false, false),
        Some(Phase::Provisioned)
    );
}

#[test]
fn reconcile_install_phase_contract() {
    use cma_runtime::decisions::reconcile_install_phase;

    assert_eq!(
        reconcile_install_phase(Phase::Installed, Phase::Credentialed),
        Some(Phase::Credentialed)
    );
    assert_eq!(
        reconcile_install_phase(Phase::Installed, Phase::Installed),
        Some(Phase::Installed)
    );
    assert_eq!(
        reconcile_install_phase(Phase::Installed, Phase::Provisioned),
        Some(Phase::Installed)
    );
    assert_eq!(
        reconcile_install_phase(Phase::Provisioned, Phase::Provisioned),
        Some(Phase::Provisioned)
    );
    assert_eq!(
        reconcile_install_phase(Phase::Provisioned, Phase::Installed),
        None
    );
    assert_eq!(
        reconcile_install_phase(Phase::Provisioned, Phase::Credentialed),
        None
    );
    assert_eq!(
        reconcile_install_phase(Phase::Credentialed, Phase::Credentialed),
        None
    );
}

#[test]
fn archive_slot_contract() {
    use cma_runtime::decisions::archive_slot;

    assert!(archive_slot(b"Aa9_-"));
    assert!(archive_slot(&[b'x'; 65]));
    assert!(!archive_slot(b""));
    assert!(!archive_slot(b"agent.name"));
    assert!(!archive_slot(b"agent/another"));
    assert!(!archive_slot("é".as_bytes()));
}

use cma_runtime::enforcement::*;

#[test]
fn protected_path_contract() {
    assert!(protected_path(b"cma", b"cma/.cma", true));
}

#[test]
fn file_identity_contract() {
    assert!(!runtime_identity_matches(true, b"sb", b"sb", 7, 8));
}

#[test]
fn removal_budget_contract() {
    assert!(removal_budget(1, 65).is_none());
}

#[test]
fn shared_file_read_contract() {
    assert!(!may_use_shared_file_read(true, false, &[], b".cma"));
    assert!(!may_use_shared_file_read(
        false,
        false,
        &[],
        b"ordinary.txt"
    ));
    assert!(may_use_shared_file_read(true, false, &[], b"ordinary.txt"));
}

#[test]
fn preserve_mode_contract() {
    assert!(preserve_mode(Some(b"true")) == Ok(true));
}

#[test]
fn bytes_at_contract() {
    assert!(!bytes_at(b"a", b"a", 1));
}

#[test]
fn response_contains_contract() {
    assert!(!response_contains(b"abcd", b""));
}

#[test]
fn response_release_contract() {
    assert!(response_release(7, 4, false) == 4);
}

#[test]
fn receiver_reexecution_contract() {
    assert!(!allow_receiver_reexecution(
        true,
        b"bootstrap",
        7,
        7,
        (b"b", Some("prior")),
        (b"b", Some("next")),
    ));
    assert!(allow_receiver_reexecution(
        true,
        b"bootstrap",
        8,
        7,
        (b"b", Some("prior")),
        (b"b", Some("next")),
    ));
    for (prior, next) in [
        (Some("same"), Some("same")),
        (None, Some("next")),
        (Some("prior"), None),
    ] {
        assert!(!allow_receiver_reexecution(
            true,
            b"bootstrap",
            8,
            7,
            (b"b", prior),
            (b"b", next),
        ));
    }
}

#[test]
fn generation_order_contract() {
    assert!(generation_at_least(b"", b""));
}

#[test]
fn receiver_reset_contract() {
    assert!(rebind_state(3) == Some(0));
}

#[test]
fn generation_reclaim_contract() {
    assert!(matches!(
        generation_reclaim(7, 8),
        GenerationReclaim::Refuse
    ));
}

#[test]
fn installation_authority_contract() {
    assert!(
        installation_authority(InstallationEvidence::Completed, Some((b"marker", false))).is_err()
    );
}

#[test]
fn restart_latch_contract() {
    assert!(restart_expired_prefix(&[600, 600, 600, 600, 600]).is_none());
}

#[test]
fn git_selector_contract() {
    assert!(!valid_git_selector(b"-main", false));
}

#[test]
fn retained_helper_contract() {
    assert!(!is_retained_helper_root(b"project/tmp/arg0"));
}

#[test]
fn agent_environment_contract() {
    assert!(!valid_agent_environment("A", "x\0y"));
    assert!(!valid_agent_environment("É", "value"));
    assert!(valid_agent_environment("_X", "é"));
}

#[test]
fn reserved_environment_contract() {
    for name in ["HOME", "PATH", "CHRONO_", "NYXID_", "NYXID_é"] {
        assert!(reserved_environment(name), "{name:?}");
    }
    for name in ["HOME_DIR", "PATH_EXTRA", "NYXID", "nyxid_"] {
        assert!(!reserved_environment(name), "{name:?}");
    }
}

#[test]
fn credential_metadata_contract() {
    assert!(
        credential_metadata(CredentialRefusal::InstallationPending).0 == "install_not_completed"
    );
}

#[test]
fn lower_hex_contract() {
    assert!(!lower_hex(b"FF", 2));
}

#[test]
fn command_receipt_contract() {
    assert!(!valid_command_receipt(
        0,
        0,
        1,
        b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    ));
    let digest = b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    assert!(valid_command_receipt(7, 7, 0, digest, digest));
    assert!(!valid_command_receipt(7, 6, 0, digest, digest));
    if let Ok(position) = usize::try_from(u64::from(u32::MAX) + 1) {
        assert!(valid_command_receipt(position, u32::MAX, 0, digest, digest));
        assert!(!valid_command_receipt(
            position,
            u32::MAX - 1,
            0,
            digest,
            digest
        ));
    }
}

#[test]
fn proxy_segment_contract() {
    use cma_runtime::proxy_path::unsafe_segment;
    assert!(unsafe_segment(b"%252e%252e"));
    assert!(unsafe_segment(b"bad%"));
    assert!(unsafe_segment(b"hello%252fworld"));
    assert!(!unsafe_segment(b"hello%2541"));
}

#[test]
fn proxy_percent_present_contract() {
    use cma_runtime::proxy_path::has_percent;
    assert!(has_percent(b"some%20text"));
    assert!(!has_percent(b"some+text"));
}

#[test]
fn proxy_decoded_segment_contract() {
    use cma_runtime::proxy_path::unsafe_decoded_segment;
    assert!(unsafe_decoded_segment(b"\x7f"));
    assert!(unsafe_decoded_segment(b".."));
    assert!(!unsafe_decoded_segment(b"name.."));
}

#[test]
fn proxy_percent_decode_contract() {
    use cma_runtime::proxy_path::percent_decode;
    assert_eq!(percent_decode(b"x%41"), Some(b"xA".to_vec()));
    assert_eq!(percent_decode(b"%252e"), Some(b"%2e".to_vec()));
    assert_eq!(percent_decode(b"%zz"), None);
}

#[test]
fn proxy_hex_digit_contract() {
    use cma_runtime::proxy_path::hex_value;
    assert_eq!(hex_value(b'A'), Some(10));
    assert_eq!(hex_value(b'f'), Some(15));
    assert_eq!(hex_value(b'g'), None);
}

#[test]
fn fence_encoding_contract() {
    assert_eq!(encode_fence(258), [0, 0, 0, 0, 0, 0, 1, 2]);
    assert_eq!(encode_fence(u64::MAX), [255; 8]);
}

#[test]
fn fence_decoding_contract() {
    assert_eq!(decode_fence(&[0, 0, 0, 0, 0, 0, 1, 2]), Some(258));
    assert_eq!(decode_fence(&[255; 8]), Some(u64::MAX));
    assert_eq!(decode_fence(&[0; 8]), None);
    assert_eq!(decode_fence(&[1; 7]), None);
}

#[test]
fn terminal_failure_contract() {
    assert!(terminal_install_failure(
        b"bad_exit_3",
        "command failed\n",
        false
    ));
    assert!(!terminal_install_failure(
        b"bad_exit_3",
        "command failed",
        true
    ));
    assert!(!terminal_install_failure(
        b"bad_exit_3",
        "bad\u{9f}detail",
        false
    ));
    assert!(terminal_install_failure(
        b"bad_exit_3",
        &"é".repeat(1024),
        false
    ));
    assert!(!terminal_install_failure(
        b"bad_exit_3",
        &"é".repeat(1025),
        false
    ));
}

#[test]
fn guarded_chunk_contract() {
    assert_eq!(guarded_chunk(b"before-sec", b"secret", false), Some(5));
    assert_eq!(guarded_chunk(b"e-secret-after", b"secret", false), None);
    assert_eq!(guarded_chunk(b"before-sec", b"secret", true), Some(10));
    assert_eq!(guarded_chunk(b"secret", b"secret", true), None);
}

#[test]
fn proxy_header_contract() {
    assert_eq!(proxy_header(b"authorization"), (true, false));
    assert_eq!(proxy_header(b"open-sandbox-api-key"), (true, false));
    assert_eq!(proxy_header(b"keep-alive"), (false, true));
    assert_eq!(proxy_header(b"connection"), (true, true));
    assert_eq!(proxy_header(b"content-type"), (false, false));
}

#[test]
fn proxy_content_encoding_contract() {
    assert!(!proxy_content_encoded(None));
    assert!(!proxy_content_encoded(Some(b"identity")));
    assert!(proxy_content_encoded(Some(b"gzip")));
    assert!(proxy_content_encoded(Some(b"Identity")));
}

#[test]
fn exact_bytes_contract() {
    assert!(exact_bytes(b"abc", b"abc"));
    assert!(!exact_bytes(b"abc", b"ab"));
}

#[test]
fn file_scope_contract() {
    assert_eq!(
        file_scope(true, true, &[], b"state", true),
        FileScope::PrivateState
    );
    assert_eq!(
        file_scope(false, false, &[], b"cma", true),
        FileScope::Unshared
    );
    assert_eq!(
        file_scope(false, false, &[], b"cma", false),
        FileScope::Allow
    );
    assert_eq!(
        file_scope(
            false,
            false,
            &[ProviderExclusion {
                path: b"",
                valid: true
            }],
            b"ordinary.txt",
            false,
        ),
        FileScope::Unshared,
    );
}

#[test]
fn ledger_replay_contract() {
    let row = |descendants| ReplayIdentity {
        scope: b"s",
        action: b"a",
        origin: b"o",
        fingerprint: b"f",
        descendants,
    };
    assert_eq!(
        ledger_replay(row(1), row(2), false),
        ReplayAdmission::Mismatch
    );
    assert_eq!(
        ledger_replay(row(1), row(1), false),
        ReplayAdmission::Superseded
    );
    assert_eq!(
        ledger_replay(row(1), row(1), true),
        ReplayAdmission::Current
    );
}

#[test]
fn checkpoint_payload_contract() {
    assert_eq!(checkpoint_payload(2, 3, 5), Ok(5));
    assert_eq!(checkpoint_payload(2, 4, 5), Err(PayloadRefusal::Limit));
    assert_eq!(
        checkpoint_payload(u64::MAX, 1, 5),
        Err(PayloadRefusal::Overflow)
    );
}

#[test]
fn platform_service_contract() {
    assert!(!platform_service_matches(
        b"catalog",
        true,
        b"slug",
        b"id",
        Some(b"catalog")
    ));
    assert!(platform_service_matches(
        b"catalog",
        false,
        b"slug",
        b"id",
        Some(b"catalog")
    ));
    assert!(platform_service_matches(
        b"slug", true, b"slug", b"id", None
    ));
}

#[test]
fn unique_service_contract() {
    assert_eq!(unique_platform_service(Some(1), Some(2)), None);
    assert_eq!(unique_platform_service(Some(1), None), Some(1));
    assert_eq!(unique_platform_service::<u8>(None, None), None);
}

#[test]
fn ledger_binding_contract() {
    let boot = "0123456789abcdef0123456789abcdef";
    assert_eq!(ledger_binding([1; 8], None), Some(([0; 8], None)));
    assert_eq!(
        ledger_binding([1; 8], Some(boot)),
        Some(([1; 8], Some(boot)))
    );
    assert_eq!(
        ledger_binding([1; 8], Some("ABCDEF0123456789ABCDEF0123456789")),
        None
    );
}

#[test]
fn ownership_session_contract() {
    assert!(!ownership_session_current(
        true, true, true, false, true, false
    ));
    assert!(ownership_session_current(
        true, true, false, false, true, true
    ));
    assert!(ownership_session_current(
        false, false, true, true, false, false
    ));
    assert!(!ownership_session_current(
        false, false, false, false, false, false
    ));
}

#[test]
fn initial_generation_contract() {
    assert!(initial_home_generation(1));
    assert!(!initial_home_generation(0));
    assert!(!initial_home_generation(2));
}

#[test]
fn bootstrap_receipt_contract() {
    let digest = [b'a'; 64];
    assert!(bootstrap_receipt_valid(
        256, false, false, &digest, &digest, true
    ));
    assert!(!bootstrap_receipt_valid(
        257, false, false, &digest, &digest, true
    ));
    assert!(!bootstrap_receipt_valid(
        1, false, false, &digest, &digest, false
    ));
    assert!(!bootstrap_receipt_valid(
        1, false, true, &digest, &digest, true
    ));
}

#[test]
fn unsafe_path_contract() {
    use cma_runtime::proxy_path::unsafe_path;

    for safe in ["/", "//", "/a/", "/a/...//b", "/a/%20/é"] {
        assert!(!unsafe_path(safe), "{safe:?}");
    }
    for refused in [
        "",
        "a/b",
        "/../",
        "/a/%252e%252e/b",
        "/a/b\\c",
        "/a/%2f",
        "/a/%x",
    ] {
        assert!(unsafe_path(refused), "{refused:?}");
    }
}

#[test]
fn github_route_contract() {
    use cma_runtime::admission::github_route_matches;

    for (selector, named, accepted) in [
        (&b"api-github"[..], true, true),
        (b"api-github", false, false),
        (b"catalog", false, true),
        (b"service", false, true),
        (b"service", true, false),
        (b"api-github-extra", true, false),
    ] {
        assert_eq!(
            github_route_matches(selector, named, b"catalog", b"service"),
            accepted
        );
    }
}

#[test]
fn mutation_scope_id_contract() {
    use cma_runtime::admission::mutation_scope_id;

    assert!(mutation_scope_id("x"));
    assert!(mutation_scope_id(&"é".repeat(128)));
    assert!(!mutation_scope_id(&"é".repeat(129)));
    assert!(!mutation_scope_id(""));
    assert!(!mutation_scope_id("a\nb"));
    assert!(!mutation_scope_id("a\u{0085}b"));
    assert!(mutation_scope_id("a\u{00a0}b"));
}

#[test]
fn mutation_envelope_contract() {
    use cma_runtime::admission::mutation_envelope;

    let id = [b'a'; 64];
    assert!(mutation_envelope(9, 9, &id, 64));
    assert!(!mutation_envelope(0, 9, &id, 1));
    assert!(!mutation_envelope(10, 9, &id, 1));
    assert!(!mutation_envelope(9, 9, &id[..63], 1));
    assert!(!mutation_envelope(9, 9, &[b'A'; 64], 1));
    assert!(!mutation_envelope(9, 9, &id, 0));
    assert!(!mutation_envelope(9, 9, &id, 65));
}

#[test]
fn workspace_admission_contract() {
    use cma_runtime::admission::{workspace_admission, Descendants::*};

    assert_eq!(workspace_admission(true, Invalidate), Some(true));
    assert_eq!(workspace_admission(true, ActivateOnSuccess), Some(false));
    assert_eq!(workspace_admission(true, Preserve), None);
    for descendants in [Preserve, Invalidate, ActivateOnSuccess] {
        assert_eq!(workspace_admission(false, descendants), None);
    }
}

#[test]
fn descendants_code_contract() {
    use cma_runtime::admission::Descendants::*;

    assert_eq!(Preserve.value(), 0);
    assert_eq!(Invalidate.value(), 1);
    assert_eq!(ActivateOnSuccess.value(), 2);
}

#[test]
fn home_binding_contract() {
    use cma_runtime::admission::home_binding_valid;

    let expected = (2, &b"sandbox"[..], &b"home"[..]);
    assert!(home_binding_valid(expected, expected, 1, None));
    assert!(home_binding_valid(expected, expected, 7, Some(&[b'b'; 64])));
    assert!(!home_binding_valid(
        expected,
        expected,
        7,
        Some(&[b'B'; 64])
    ));
    assert!(!home_binding_valid(
        expected,
        expected,
        7,
        Some(&[b'b'; 63])
    ));
    assert!(!home_binding_valid(expected, expected, 0, None));
    assert!(!home_binding_valid(
        (2, b"sandbox", b"other"),
        expected,
        1,
        None
    ));
    assert!(!home_binding_valid(
        (2, b"other", b"home"),
        expected,
        1,
        None
    ));
    assert!(!home_binding_valid(
        (1, b"sandbox", b"home"),
        expected,
        1,
        None
    ));
}

#[test]
fn install_record_identity_contract() {
    use cma_runtime::admission::install_record_identity;

    assert!(install_record_identity((2, b"sandbox"), (2, b"sandbox")));
    assert!(!install_record_identity((1, b"sandbox"), (2, b"sandbox")));
    assert!(!install_record_identity((2, b"other"), (2, b"sandbox")));
}

#[test]
fn install_receipt_identity_contract() {
    use cma_runtime::admission::install_receipt_identity;

    let expected = (&b"operation"[..], &b"hash"[..], 2);
    assert!(install_receipt_identity(expected, expected));
    assert!(!install_receipt_identity((b"other", b"hash", 2), expected));
    assert!(!install_receipt_identity(
        (b"operation", b"other", 2),
        expected
    ));
    assert!(!install_receipt_identity(
        (b"operation", b"hash", 3),
        expected
    ));
}

#[test]
fn admission_fence_present_contract() {
    use cma_runtime::admission::admission_fence_present;

    assert!(!admission_fence_present(0));
    assert!(admission_fence_present(1));
    assert!(admission_fence_present(u64::MAX));
}

#[test]
fn admission_fence_contract() {
    use cma_runtime::admission::admission_fence_refusal;

    assert_eq!(admission_fence_refusal(2, 3, None), Some(3));
    assert_eq!(admission_fence_refusal(2, 3, Some(5)), Some(3));
    assert_eq!(admission_fence_refusal(3, 3, Some(5)), Some(5));
    assert_eq!(admission_fence_refusal(5, 3, Some(5)), None);
    assert_eq!(admission_fence_refusal(3, 3, None), None);
}

#[test]
fn receiver_update_contract() {
    use cma_runtime::enforcement::receiver_update;

    let seed = b"new-generation";
    for (previous, next) in [(0, 0), (1, 1), (2, 0), (3, 0), (7, 0)] {
        let row = receiver_update("scope", "operation", (seed, Some("boot")), previous).unwrap();
        assert_eq!(row.scope, "scope");
        assert_eq!(row.operation, "operation");
        assert_eq!(row.generation, b"new-generation");
        assert_eq!(row.boot_id, Some("boot"));
        assert_eq!(row.state, next);
        assert_eq!(row.terminal_rank, None);
        assert_eq!(row.outcome, None);
    }
    assert!(receiver_update("scope", "operation", (seed, None), 4).is_none());
}

#[test]
fn receiver_reserve_contract() {
    use cma_runtime::enforcement::{receiver_update, reserve_receiver};

    let row = receiver_update("home", "one", (b"sequence", Some("boot")), 1).unwrap();
    assert_eq!(reserve_receiver(row, Err(17u8)).err(), Some(17));
    let row = receiver_update("home", "one", (b"sequence", Some("boot")), 1).unwrap();
    let granted = reserve_receiver(row, Ok::<(), u8>(())).unwrap();
    assert_eq!(granted.operation, "one");
    assert_eq!(granted.boot_id, Some("boot"));
    assert_eq!(granted.state, 1);
    assert_eq!(granted.terminal_rank, None);
    assert_eq!(granted.outcome, None);
}

#[test]
fn parent_barriers_contract() {
    use cma_runtime::admission::{parent_barriers, LedgerScope, ParentRead};

    let blocked = Some(Some((17, true)));
    let active = Some(Some((7, false)));
    assert_eq!(
        parent_barriers(LedgerScope::Sandbox, blocked, blocked),
        ParentRead::Ready(0, 0)
    );
    for scope in [LedgerScope::Credential, LedgerScope::Workspace] {
        assert_eq!(parent_barriers(scope, None, blocked), ParentRead::Sandbox);
        assert_eq!(
            parent_barriers(scope, Some(None), blocked),
            ParentRead::Ready(0, 0)
        );
        assert_eq!(
            parent_barriers(scope, active, blocked),
            ParentRead::Ready(7, 0)
        );
        assert_eq!(
            parent_barriers(scope, blocked, None),
            ParentRead::Superseded
        );
    }
    let agent = LedgerScope::AgentSlot("work");
    assert_eq!(parent_barriers(agent, None, blocked), ParentRead::Sandbox);
    assert_eq!(
        parent_barriers(agent, blocked, None),
        ParentRead::Superseded
    );
    assert_eq!(
        parent_barriers(agent, active, None),
        ParentRead::Workspace("work")
    );
    assert_eq!(
        parent_barriers(agent, active, blocked),
        ParentRead::Superseded
    );
    assert_eq!(
        parent_barriers(agent, active, Some(Some((3, false)))),
        ParentRead::Ready(7, 3)
    );
}

#[test]
fn receipt_admission_contract() {
    use cma_runtime::admission::{receipt_admission, Descendants::*};
    assert_eq!(receipt_admission(true, 6, Some(7), Preserve), None);
    assert_eq!(receipt_admission(true, 7, Some(7), Invalidate), None);
    assert_eq!(
        receipt_admission(true, 8, Some(7), Invalidate),
        Some((1, 1))
    );
    assert_eq!(
        receipt_admission(true, 8, None, ActivateOnSuccess),
        Some((1, 0))
    );
    assert_eq!(receipt_admission(true, 1, None, Preserve), Some((1, 0)));
    assert_eq!(
        receipt_admission(false, 1, Some(u64::MAX), Invalidate),
        Some((0, 0))
    );
}

#[test]
fn install_dispatch_contract() {
    use cma_runtime::admission::{
        install_dispatch, InstallAction as A, InstallEvent as E, InstallPhase as P,
    };
    assert_eq!(install_dispatch(E::Absent), A::TryCreate);
    assert_eq!(install_dispatch(E::Existing), A::Replay);
    assert_eq!(install_dispatch(E::Admission(false)), A::Replay);
    assert_eq!(install_dispatch(E::Admission(true)), A::Execute);
    for (phase, action) in [
        (P::Started, A::InProgress),
        (P::Completed, A::ReturnReceipt),
        (P::Failed, A::ReturnFailure),
        (P::Indeterminate, A::Unknown),
    ] {
        assert_eq!(install_dispatch(E::Replay(phase, false)), A::Mismatch);
        assert_eq!(install_dispatch(E::Replay(phase, true)), action);
    }
    assert_eq!(
        install_dispatch(E::Replay(P::Inherited, false)),
        A::ModeConflict
    );
    assert_eq!(install_dispatch(E::Execution(Ok(()))), A::WriteCompleted);
    assert_eq!(
        install_dispatch(E::Execution(Err(true))),
        A::WriteIndeterminate
    );
    assert_eq!(install_dispatch(E::Execution(Err(false))), A::WriteFailed);
}

#[test]
fn install_record_contract() {
    use cma_runtime::admission::{
        install_record_refusal, InstallCorruption as C, InstallPhase as P,
    };
    assert_eq!(
        install_record_refusal(false, P::Failed, false, false, false),
        Some(C::Identity)
    );
    assert_eq!(
        install_record_refusal(true, P::Started, false, true, true),
        Some(C::Request)
    );
    assert_eq!(
        install_record_refusal(true, P::Completed, true, false, true),
        Some(C::Receipt)
    );
    assert_eq!(
        install_record_refusal(true, P::Failed, true, true, false),
        Some(C::Failure)
    );
    assert_eq!(
        install_record_refusal(true, P::Inherited, false, true, false),
        None
    );
    assert_eq!(
        install_record_refusal(true, P::Indeterminate, true, false, false),
        None
    );
}

#[test]
fn command_limits_contract() {
    use cma_runtime::admission::{command_limits, LimitRefusal::*};
    assert_eq!(command_limits(0, 0, 0), Some(Timeout));
    assert_eq!(command_limits(601, 1, 0), Some(Timeout));
    assert_eq!(command_limits(600, 599, 0), Some(Total));
    assert_eq!(command_limits(1, 1801, 0), Some(Total));
    assert_eq!(command_limits(1, 1, 0), Some(Output));
    assert_eq!(command_limits(1, 1, 32769), Some(Output));
    assert_eq!(command_limits(600, 600, 32768), None);
}

#[test]
fn install_input_contract() {
    use cma_runtime::admission::{install_input, InstallInput::*};
    assert_eq!(install_input(257, false, false, false), Operation);
    assert_eq!(install_input(3, false, true, true), Operation);
    assert_eq!(install_input(3, true, false, true), Operation);
    assert_eq!(install_input(256, false, false, false), Digest);
    assert_eq!(install_input(256, false, false, true), CheckBounds);
}

#[test]
fn command_batch_contract() {
    use cma_runtime::admission::{command_batch, CommandRefusal::*};
    assert_eq!(command_batch(&[b"x", b"a\0b", b""]), Some(At(1)));
    assert_eq!(command_batch(&[b"", b"x"]), Some(At(0)));
    let full = vec![b'x'; 16384];
    let oversized = vec![b'x'; 16385];
    assert_eq!(command_batch(&[&full]), None);
    assert_eq!(command_batch(&[&full, &oversized]), Some(At(1)));
    assert_eq!(command_batch(&[b"x".as_slice(); 64]), None);
    assert_eq!(command_batch(&[b"".as_slice(); 65]), Some(TooMany));
}

#[test]
fn file_security_contract() {
    use cma_runtime::enforcement::{same_file_security, FileSecurity};
    let original = FileSecurity {
        device: 1,
        inode: 2,
        uid: 3,
        gid: 4,
        mode: 0o600,
    };
    assert!(same_file_security(original, original));
    for difference in [
        FileSecurity {
            device: 5,
            ..original
        },
        FileSecurity {
            inode: 5,
            ..original
        },
        FileSecurity { uid: 5, ..original },
        FileSecurity { gid: 5, ..original },
        FileSecurity {
            mode: 0o644,
            ..original
        },
    ] {
        assert!(!same_file_security(original, difference));
    }
}

#[test]
fn file_observation_contract() {
    use cma_runtime::enforcement::{same_file_observation, FileObservation, FileSecurity};
    let security = FileSecurity {
        device: 1,
        inode: 2,
        uid: 3,
        gid: 4,
        mode: 0o600,
    };
    let original = FileObservation {
        security,
        links: 1,
        size: 5,
        modified: (3, 10),
        changed: (5, 20),
    };
    assert!(same_file_observation(original, original));
    for difference in [
        FileObservation {
            security: FileSecurity {
                inode: 4,
                ..security
            },
            ..original
        },
        FileObservation {
            links: 2,
            ..original
        },
        FileObservation {
            size: 6,
            ..original
        },
        FileObservation {
            modified: (4, 10),
            ..original
        },
        FileObservation {
            modified: (3, 11),
            ..original
        },
        FileObservation {
            changed: (6, 20),
            ..original
        },
        FileObservation {
            changed: (5, 21),
            ..original
        },
    ] {
        assert!(!same_file_observation(original, difference));
    }
}

#[test]
fn acl_absence_contract() {
    use cma_runtime::enforcement::acl_absent;
    assert!(acl_absent(-1, Some(61), 61));
    assert!(!acl_absent(0, Some(61), 61));
    assert!(!acl_absent(-1, None, 61));
    assert!(!acl_absent(-1, Some(13), 61));
}

#[test]
fn journal_replay_contract() {
    use cma_runtime::admission::{journal_replay, JournalKey};
    let fields: [&[u8]; 5] = [b"op", b"request", b"payload", b"sandbox", b"setup"];
    let parts = |f: [&'static [u8]; 5]| JournalKey::Workspace(f[0], f[1], f[2], f[3], f[4]);
    let key = JournalKey::Mutation(b"id", b"digest", b"payload");
    assert!(journal_replay(key, key, true));
    assert!(!journal_replay(
        key,
        JournalKey::Mutation(b"id", b"digest", b"x"),
        true
    ));
    assert!(!journal_replay(
        key,
        JournalKey::Request(b"id", b"digest", b"payload"),
        true
    ));
    assert!(journal_replay(parts(fields), parts(fields), true));
    assert!(!journal_replay(parts(fields), parts(fields), false));
    for i in 0..5 {
        let mut changed = fields;
        changed[i] = b"different";
        assert!(!journal_replay(parts(fields), parts(changed), true));
    }
}

#[test]
fn worktree_identity_contract() {
    use cma_runtime::admission::worktree_identity;
    let limit = [b'a'; 256];
    assert!(worktree_identity(true, &limit, &limit));
    assert!(!worktree_identity(true, &[0; 257], &[0; 257]));
    assert!(!worktree_identity(true, b"add", b"remove"));
    assert!(!worktree_identity(false, &limit, &limit));
}

#[test]
fn journal_shape_contract() {
    use cma_runtime::admission::{journal_shape, JournalShape as Shape, JournalStatus as Status};
    assert_eq!(journal_shape(Status::Started, false, false), Shape::Valid);
    assert_eq!(journal_shape(Status::Started, true, false), Shape::Invalid);
    assert_eq!(journal_shape(Status::Completed, true, false), Shape::Valid);
    assert_eq!(journal_shape(Status::Completed, true, true), Shape::Invalid);
    assert_eq!(journal_shape(Status::Failed, true, true), Shape::Invalid);
    assert_eq!(
        journal_shape(Status::Failed, false, false),
        Shape::MissingFailure
    );
    assert_eq!(
        journal_shape(Status::Indeterminate, false, false),
        Shape::MissingFailure
    );
    assert_eq!(
        journal_shape(Status::Failed, false, true),
        Shape::ValidateFailure
    );
    assert_eq!(
        journal_shape(Status::Indeterminate, false, true),
        Shape::ValidateIndeterminate
    );
    assert_eq!(
        journal_shape(Status::Indeterminate, true, true),
        Shape::Invalid
    );
}

#[test]
fn journal_failure_contract() {
    use cma_runtime::admission::journal_failure;
    assert!(journal_failure(b"code", "detail", false, None));
    assert!(journal_failure(
        b"outcome_unknown",
        "detail",
        false,
        Some(b"outcome_unknown")
    ));
    assert!(!journal_failure(
        b"code",
        "detail",
        false,
        Some(b"outcome_unknown")
    ));
    assert!(!journal_failure(b"code", "detail", true, None));
    assert!(!journal_failure(b"code", "", false, None));
    assert!(!journal_failure(b"UPPER", "detail", false, None));
}

#[test]
fn workspace_identity_contract() {
    use cma_runtime::admission::workspace_identity;
    let digest = [b'a'; 64];
    let valid = |id: &[u8], kind: &[u8], op: &[u8]| {
        workspace_identity(id, kind, op, b"primary", b"alias", &digest)
    };
    assert!(valid(b"ID_01", b"setup", b"alias"));
    assert!(!valid(b"ID_01", b"remove", b"alias"));
    assert!(!valid(b"ID_01", b"prepare", b"alias"));
    assert!(valid(&[b'A'; 128], b"prepare", b"primary"));
    assert!(!valid(&[b'A'; 129], b"prepare", b"primary"));
    assert!(!valid(b"w/x", b"setup", b"primary"));
    assert!(!workspace_identity(
        b"w",
        b"setup",
        b"primary",
        b"primary",
        b"alias",
        &[b'A'; 64]
    ));
}

#[test]
fn journal_code_contract() {
    use cma_runtime::admission::{indeterminate_journal_code as code, JournalOperation::*};
    assert_eq!(code(AgentOpen), "agent_open_outcome_unknown");
    assert_eq!(code(AgentClose), "agent_close_outcome_unknown");
    assert_eq!(code(RuntimeMutation), "runtime_mutation_outcome_unknown");
    assert_eq!(code(WorkspacePrepare), "workspace_prepare_outcome_unknown");
    assert_eq!(code(WorkspaceSetup), "workspace_setup_outcome_unknown");
    assert_eq!(code(WorkspaceRemove), "workspace_remove_outcome_unknown");
}

#[test]
fn journal_subject_contract() {
    use cma_runtime::admission::journal_subject;
    assert!(journal_subject(true, None, None));
    assert!(!journal_subject(false, None, None));
    let valid = Some((b"sha".as_slice(), true));
    assert!(!journal_subject(true, valid, None));
    assert!(journal_subject(false, valid, valid));
    assert!(!journal_subject(true, valid, Some((b"other", true))));
    assert!(!journal_subject(true, valid, Some((b"sha", false))));
}

#[test]
fn journal_outcome_contract() {
    use cma_runtime::admission::{journal_outcome, JournalOutcome as Result, JournalStatus as S};
    assert_eq!(journal_outcome(S::Started, 1), Result::Resume(1));
    assert_eq!(journal_outcome(S::Completed, 2), Result::ReturnReceipt(2));
    assert_eq!(journal_outcome(S::Failed, 3), Result::ReturnFailure(3));
    assert_eq!(
        journal_outcome(S::Indeterminate, 4),
        Result::ReturnIndeterminate(4)
    );
}

#[test]
fn workspace_operation_contract() {
    use cma_runtime::admission::{
        indeterminate_journal_code, workspace_operation, JournalOperation as Kind,
    };
    assert_eq!(
        workspace_operation(b"prepare"),
        Some(Kind::WorkspacePrepare)
    );
    assert_eq!(workspace_operation(b"setup"), Some(Kind::WorkspaceSetup));
    assert_eq!(workspace_operation(b"remove"), Some(Kind::WorkspaceRemove));
    assert_eq!(
        indeterminate_journal_code(workspace_operation(b"setup").unwrap()),
        "workspace_setup_outcome_unknown"
    );
    for tag in [
        b"".as_slice(),
        b"Setup",
        b"setup ",
        b"credential-setup",
        b"setup\0",
        b"removeX",
    ] {
        assert_eq!(workspace_operation(tag), None);
    }
}

#[test]
fn journal_owner_contract() {
    use cma_runtime::admission::journal_owner;
    assert!(journal_owner(b"home", b"home", true));
    assert!(!journal_owner(b"home", b"home", false));
    assert!(!journal_owner(b"home", b"other", true));
    assert!(!journal_owner(b"home", b"homs", true));
}

#[test]
fn mutation_header_contract() {
    use cma_runtime::admission::mutation_header;
    let hex = [b'a'; 64];
    assert!(mutation_header(&[b'x'; 256], &hex, &hex));
    assert!(!mutation_header(&[b'x'; 257], &hex, &hex));
    assert!(!mutation_header(b"op", &hex, &[b'A'; 64]));
    assert!(!mutation_header(b"op", &hex[..63], &hex));
}

#[test]
fn journal_binding_contract() {
    use cma_runtime::admission::{journal_binding, JournalMismatch::*};
    assert_eq!(journal_binding(1, 1, None, None), None);
    assert_eq!(journal_binding(2, 1, Some(10), None), Some(Version));
    assert_eq!(journal_binding(1, 1, Some(10), None), Some(Generation));
    assert_eq!(journal_binding(1, 1, None, Some(10)), Some(Generation));
    assert_eq!(journal_binding(1, 1, Some(10), Some(11)), Some(Generation));
    assert_eq!(journal_binding(1, 1, Some(10), Some(10)), None);
}

#[test]
fn worktree_binding_contract() {
    use cma_runtime::admission::worktree_binding;
    let a = &[b'a'; 64];
    for base in [None, Some(true)] {
        let check = |payload: &[u8], workspace, name, wire| {
            worktree_binding(b"id", b"id", a, payload, (workspace, name), base, wire)
        };
        assert!(check(a, true, true, true));
        assert!(!check(&[b'b'; 64], true, true, true));
        assert!(!check(a, false, true, true));
        assert!(!check(a, true, false, true));
        assert!(!check(a, true, true, false));
        assert!(!worktree_binding(
            b"id",
            b"op",
            a,
            a,
            (true, true),
            base,
            true
        ));
    }
    assert!(!worktree_binding(
        b"id",
        b"id",
        a,
        a,
        (true, true),
        Some(false),
        true
    ));
}

#[test]
fn mutation_binding_contract() {
    use cma_runtime::admission::{mutation_binding, AgentEvidence::*};
    let a = &[b'a'; 64];
    let b = &[b'b'; 64];
    let check = |payload: &[u8], evidence| mutation_binding(b"id", a, payload, evidence);
    for evidence in [
        Close(true, true, true),
        Remove(true, b"id", true),
        Skill(b"id", a, true),
    ] {
        assert!(check(a, evidence));
        assert!(!check(b, evidence));
    }
    assert!(check(b, Open(true, true, true, true)));
    assert!(check(b, Create(true, b"id")));
    assert!(!check(a, Skill(b"id", b, true)));
    assert!(!check(a, Skill(b"op", a, true)));
    assert!(!check(a, Remove(true, b"id", false)));
    assert!(!check(a, Close(true, false, true)));
}

#[test]
fn receipt_binding_contract() {
    use cma_runtime::admission::{receipt_binding, ReceiptEvidence::*};
    let key: (&[u8], &[u8], &[u8]) = (b"op", &[b'a'; 64], b"target");
    let check = |e| receipt_binding(key, key, e);
    assert!(check(TargetOnly));
    assert!(!receipt_binding((b"id", key.1, key.2), key, TargetOnly));
    assert!(!receipt_binding(
        (key.0, &[b'b'; 64], key.2),
        key,
        TargetOnly
    ));
    assert!(!receipt_binding((key.0, key.1, b"other"), key, TargetOnly));
    assert!(!check(AgentHome(false)));
    assert!(!check(AgentOpen {
        cwd: (b"a", b"a"),
        home: (b"h", b"h"),
        conversation: Some(b"")
    }));
    assert!(!check(Skill {
        skill: (b"s", b"s"),
        archive: (key.1, &[b'b'; 64])
    }));
    assert!(!check(WorktreeRemove(b"a", b"b")));
    let add = |base, branch| {
        check(WorktreeAdd {
            name: (b"a", b"a"),
            branch: (branch, b"cma/a"),
            path_matches: true,
            base,
        })
    };
    assert!(add(&[b'f'; 40], b"cma/a"));
    assert!(!add(&[b'F'; 40], b"cma/a"));
    assert!(!add(&[b'f'; 64], b"cma/b"));
}

#[test]
fn workspace_receipt_contract() {
    use cma_runtime::admission::{workspace_receipt, SourceCommit::*};
    let key: (&[u8], &[u8], &[u8]) = (b"id", b"hash", b"ws");
    let commit = &[b'a'; 40];
    let test = |kind, reported| {
        workspace_receipt(key, key, (b"name", b"name"), true, commit, kind, reported)
    };
    assert!(test(Absent, None));
    assert!(!test(Absent, Some(commit)));
    assert!(!test(Snapshot, None));
    assert!(test(Snapshot, Some(&[b'f'; 64])));
    assert!(!test(Snapshot, Some(&[b'A'; 40])));
    assert!(test(Public(commit), Some(commit)));
    assert!(!test(Public(commit), Some(&[b'b'; 40])));
    assert!(!workspace_receipt(
        key,
        key,
        (b"x", b"y"),
        true,
        commit,
        Absent,
        None
    ));
    assert!(!workspace_receipt(
        key,
        key,
        (b"x", b"x"),
        false,
        commit,
        Absent,
        None
    ));
}

#[test]
fn setup_receipts_contract() {
    use cma_runtime::admission::{setup_receipts, SetupCommand};
    let key: (&[u8], &[u8], &[u8]) = (b"id", b"hash", b"ws");
    let first = SetupCommand {
        index: 0,
        exit_code: 0,
        stdout: &[b'a'; 64],
        stderr: &[b'f'; 64],
    };
    let second = SetupCommand { index: 1, ..first };
    let check = |rows: &[SetupCommand]| setup_receipts(key, key, 2, rows);
    assert!(setup_receipts(key, key, 0, &[]));
    assert!(check(&[first, second]));
    assert!(!check(&[first]));
    assert!(!check(&[first, second, second]));
    assert!(!check(&[second, first]));
    assert!(!check(&[
        first,
        SetupCommand {
            exit_code: 1,
            ..second
        }
    ]));
    assert!(!check(&[
        first,
        SetupCommand {
            stdout: &[b'A'; 64],
            ..second
        }
    ]));
    assert!(!check(&[
        first,
        SetupCommand {
            stderr: &[b'a'; 63],
            ..second
        }
    ]));
    assert!(!setup_receipts((key.0, key.1, b"other"), key, 0, &[]));
}

#[test]
fn staging_key_contract() {
    use cma_runtime::discard::staging_key;
    let key: (&[u8], &[u8]) = (b"id", &[b'a'; 64]);
    assert!(staging_key(key, key));
    assert!(!staging_key(key, (b"ix", key.1)));
    assert!(!staging_key(key, (key.0, &[b'b'; 64])));
}

#[test]
fn legacy_isolation_contract() {
    use cma_runtime::discard::{legacy_isolation, DiscardState::*};
    let key: (&[u8], &[u8]) = (b"id", b"hash");
    let state = Isolated((7, 9));
    let check =
        |s, size, expected, proof| legacy_isolation(s, (7, 9), size, key, key, expected, proof);
    assert!(check(state, 32, key, None));
    assert!(check(state, 32, key, Some((b"path", b"path"))));
    assert!(!check(state, 32, key, Some((b"path", b"past"))));
    assert!(!check(state, 31, key, None));
    assert!(!check(state, 32, (b"id", b"else"), None));
    for other in [
        Unmarked,
        Legacy,
        Pending((7, 9)),
        Absent,
        Isolated((8, 9)),
        Isolated((7, 8)),
    ] {
        assert!(!check(other, 32, key, None));
    }
}

#[test]
fn discard_join_contract() {
    use cma_runtime::discard::{discard_join, DiscardState::*, JoinDecision::*, StageObservation};
    let stage = StageObservation {
        identity: (7, 9),
        cloned: true,
        setup_running: false,
    };
    let check =
        |state, observed, present| discard_join(state, observed, present, false, false, false);
    assert_eq!(check(Unmarked, None, false), RequireJoin);
    assert_eq!(check(Unmarked, Some(stage), true), VerifyCheckout((7, 9)));
    assert_eq!(
        check(
            Unmarked,
            Some(StageObservation {
                setup_running: true,
                ..stage
            }),
            true
        ),
        RequireJoin
    );
    assert_eq!(
        check(
            Unmarked,
            Some(StageObservation {
                cloned: false,
                ..stage
            }),
            true
        ),
        RequireJoin
    );
    assert_eq!(
        discard_join(Unmarked, Some(stage), true, true, true, true),
        RequireJoin
    );
    assert_eq!(
        discard_join(Unmarked, None, false, false, true, false),
        NoWriter
    );
    assert_eq!(
        discard_join(Unmarked, None, false, false, false, true),
        NoWriter
    );
    assert_eq!(check(Legacy, None, false), RequireJoin);
    assert_eq!(check(Legacy, Some(stage), true), RequireJoin);
    assert_eq!(check(Legacy, Some(stage), false), VerifyLegacyTrash((7, 9)));
    assert_eq!(
        check(Pending((8, 9)), Some(stage), true),
        VerifyCheckout((8, 9))
    );
    for state in [Isolated((7, 9)), Absent] {
        assert_eq!(check(state, None, true), RequireJoin);
        assert_eq!(check(state, None, false), NoWriter);
    }
}

#[test]
fn discard_plan_contract() {
    use cma_runtime::discard::{discard_plan, DiscardPlan::*, DiscardState::*};
    let id = (1, 2);
    assert_eq!(discard_plan(Unmarked, false, None), MarkAbsent);
    assert_eq!(discard_plan(Unmarked, false, Some(id)), MissingEvidence);
    assert_eq!(discard_plan(Unmarked, true, None), Start);
    assert_eq!(discard_plan(Legacy, true, Some(id)), Start);
    assert_eq!(discard_plan(Legacy, false, Some(id)), VerifyLegacy(id));
    assert_eq!(discard_plan(Absent, false, None), Complete);
    assert_eq!(discard_plan(Isolated(id), false, None), Release(id));
    for present in [false, true] {
        assert_eq!(discard_plan(Legacy, present, None), MissingIdentity);
        assert_eq!(discard_plan(Pending(id), present, None), Resume(id));
    }
    for marker in [Isolated(id), Absent] {
        assert_eq!(discard_plan(marker, true, Some(id)), Reappeared);
    }
}

#[test]
fn discard_preflight_contract() {
    use cma_runtime::discard::{discard_preflight, DiscardState::*, Preparation::*};
    let id = (4, 5);
    let check =
        |state, checkpoint, started| discard_preflight(state, checkpoint, started, true, false);
    assert_eq!(check(Unmarked, None, None), ReadSetupMarker);
    assert_eq!(check(Unmarked, None, Some(false)), ClearUnrecorded);
    assert_eq!(check(Unmarked, None, Some(true)), Verify(None));
    assert_eq!(
        discard_preflight(Unmarked, None, Some(false), false, false),
        Verify(None)
    );
    assert_eq!(
        discard_preflight(Unmarked, None, Some(false), false, true),
        ClearUnrecorded
    );
    for state in [Isolated(id), Pending(id)] {
        assert_eq!(check(state, Some((4, 6)), None), IdentityConflict);
        assert_eq!(check(state, Some((3, 5)), None), IdentityConflict);
        assert_eq!(check(state, None, None), Verify(Some(id)));
    }
    for state in [Legacy, Absent, Unmarked] {
        assert_eq!(check(state, Some(id), None), Verify(Some(id)));
    }
}

#[test]
fn discard_absence_contract() {
    use cma_runtime::discard::{discard_absence, Absence::*, DiscardState::*};
    assert_eq!(discard_absence(Absent, true, false, None), Conflict);
    assert_eq!(
        discard_absence(Unmarked, true, false, None),
        ReadSetupMarker
    );
    for state in [Absent, Unmarked] {
        assert_eq!(discard_absence(state, false, false, None), ReadSetupMarker);
        assert_eq!(discard_absence(state, false, false, Some(true)), Conflict);
        assert_eq!(
            discard_absence(state, false, false, Some(false)),
            Consistent
        );
        assert_eq!(discard_absence(state, true, true, Some(true)), Consistent);
    }
    for state in [Legacy, Pending((1, 2)), Isolated((1, 2))] {
        assert_eq!(discard_absence(state, true, false, Some(true)), Consistent);
    }
}

#[test]
fn writer_file_contract() {
    use cma_runtime::discard::{writer_file, WriterFile::*};
    assert!(writer_file(Lock, true, 0));
    assert!(!writer_file(Lock, true, 1));
    assert!(!writer_file(Lock, false, 0));
    assert!(writer_file(Record, true, 4096));
    assert!(!writer_file(Record, true, 4097));
    assert!(!writer_file(Record, false, 1));
}

#[test]
fn writer_claim_contract() {
    use cma_runtime::discard::{writer_claim, RemovalWriter};
    let last = RemovalWriter {
        sandbox: b"seat",
        home: b"home",
        generation: 9,
        boot: b"a",
    };
    let check = |next| writer_claim(Some(last), next);
    assert!(writer_claim(None, last));
    assert!(check(RemovalWriter { boot: b"b", ..last }));
    assert!(check(RemovalWriter {
        generation: u64::MAX,
        ..last
    }));
    assert!(!check(RemovalWriter {
        generation: 8,
        ..last
    }));
    assert!(!check(RemovalWriter {
        sandbox: b"seAt",
        ..last
    }));
    assert!(!check(RemovalWriter {
        home: b"Home",
        ..last
    }));
}

#[test]
fn writer_guard_contract() {
    use cma_runtime::discard::{writer_guard, RemovalWriter};
    let key = RemovalWriter {
        sandbox: b"s",
        home: b"h",
        generation: 7,
        boot: b"one",
    };
    assert!(writer_guard(Some(key), key));
    assert!(!writer_guard(None, key));
    for changed in [
        RemovalWriter {
            sandbox: b"x",
            ..key
        },
        RemovalWriter { home: b"x", ..key },
        RemovalWriter {
            boot: b"two",
            ..key
        },
        RemovalWriter {
            generation: 6,
            ..key
        },
        RemovalWriter {
            generation: 8,
            ..key
        },
    ] {
        assert!(!writer_guard(Some(key), changed));
    }
}

#[test]
fn slot_binding_contract() {
    use cma_runtime::discard::slot_binding;
    assert_eq!(
        slot_binding((b"id", b"project"), (b"id", b"project")),
        Some(true)
    );
    assert_eq!(slot_binding((b"id", b"project"), (b"id", b"Project")), None);
    assert_eq!(
        slot_binding((b"ix", b"project"), (b"id", b"project")),
        Some(false)
    );
    assert_eq!(
        slot_binding((b"ix", b"other"), (b"id", b"project")),
        Some(false)
    );
}

#[test]
fn removal_scope_contract() {
    use cma_runtime::discard::{removal_scope, RemovalScope::*};
    assert_eq!(removal_scope(true, false), None);
    assert_eq!(removal_scope(true, true), Some(ReplayPredecessor));
    assert_eq!(removal_scope(false, false), Some(CheckLiveName));
    assert_eq!(removal_scope(false, true), Some(CheckLiveName));
}

#[test]
fn visible_child_contract() {
    use cma_runtime::discard::{visible_child, RemovalScope::*};
    for scope in [CheckLiveName, ReplayPredecessor] {
        assert!(visible_child(Some(true), true, true, scope));
        assert!(!visible_child(Some(true), true, false, scope));
        assert!(!visible_child(Some(true), false, true, scope));
        assert!(!visible_child(None, true, false, scope));
        assert!(visible_child(None, false, false, scope));
        assert!(!visible_child(Some(false), false, true, scope));
    }
    assert!(!visible_child(Some(false), true, false, CheckLiveName));
    assert!(visible_child(Some(false), true, false, ReplayPredecessor));
}

#[test]
fn inventory_complete_contract() {
    use cma_runtime::discard::{inventory_complete, InventoryRow};
    let own = InventoryRow {
        binding: Some(true),
        requested: true,
        absent: false,
    };
    let missing = InventoryRow {
        binding: None,
        requested: true,
        absent: false,
    };
    let foreign = InventoryRow {
        binding: Some(false),
        requested: false,
        absent: false,
    };
    assert!(inventory_complete(&[]));
    assert!(inventory_complete(&[
        own,
        foreign,
        InventoryRow {
            absent: true,
            ..missing
        }
    ]));
    assert!(!inventory_complete(&[own, foreign, missing]));
    assert!(!inventory_complete(&[
        foreign,
        InventoryRow {
            requested: false,
            ..own
        }
    ]));
    assert!(!inventory_complete(&[InventoryRow {
        requested: true,
        absent: true,
        ..foreign
    }]));
}

#[test]
fn removal_inventory_contract() {
    use cma_runtime::discard::removal_inventory;
    let pair: (&[u8], &[u8]) = (b"one", b"one");
    assert!(removal_inventory(0, 0, &[]));
    assert!(removal_inventory(1, 1, &[pair]));
    assert!(!removal_inventory(1, 2, &[pair]));
    assert!(!removal_inventory(2, 1, &[pair]));
    assert!(!removal_inventory(2, 2, &[pair]));
    assert!(!removal_inventory(2, 2, &[pair, (b"two", b"tWo")]));
}

#[test]
fn stop_evidence_contract() {
    use cma_runtime::discard::stop_evidence;
    let key: (&[u8], &[u8]) = (b"op", b"a");
    assert!(stop_evidence(key, true, None));
    assert!(!stop_evidence(key, false, None));
    let call = |op, slot, live| stop_evidence(key, true, Some((op, slot, live)));
    assert!(call(key.0, key.1, 0));
    assert!(!call(key.0, key.1, 1));
    assert!(!call(b"ox", key.1, 0));
    assert!(!call(key.0, b"b", 0));
    assert!(!stop_evidence(key, false, Some((key.0, key.1, 0))));
}

#[test]
fn children_joined_contract() {
    use cma_runtime::discard::children_joined;
    assert!(children_joined(0));
    assert!(!children_joined(1));
    assert!(!children_joined(usize::MAX));
}

#[test]
fn trash_identity_contract() {
    use cma_runtime::discard::trash_identity;
    let id = (5, 11);
    assert!(trash_identity(id, true, id));
    assert!(!trash_identity(id, false, id));
    assert!(!trash_identity(id, true, (5, 12)));
    assert!(!trash_identity(id, true, (6, 11)));
}

#[test]
fn session_root_contract() {
    use cma_runtime::discard::session_root;
    assert!(session_root(4, 7, 7, 4, 4, 'T'));
    assert!(!session_root(4, 7, 8, 4, 4, 'S'));
    assert!(!session_root(4, 7, 7, 4, 3, 'S'));
    assert!(!session_root(4, 7, 7, 3, 4, 'S'));
    for state in ['X', 'Z'] {
        assert!(!session_root(4, 7, 7, 4, 4, state));
    }
}

#[test]
fn session_member_contract() {
    use cma_runtime::discard::session_member;
    assert!(!session_member(7, None));
    assert!(!session_member(7, Some(8)));
    assert!(session_member(7, Some(7)));
    assert!(session_member(u64::MAX, Some(7)));
}

#[test]
fn writer_descendant_contract() {
    use cma_runtime::discard::writer_descendant;
    assert!(!writer_descendant(1, 5, Some(4), None));
    assert!(writer_descendant(2, 5, Some(5), None));
    assert!(!writer_descendant(3, 5, Some(6), Some(7)));
    assert!(writer_descendant(9, 5, Some(6), Some(5)));
}

#[test]
fn setup_exempt_contract() {
    use cma_runtime::discard::setup_exempt;
    let current = (42, 101);
    for state in ['S', 'R', 'T', 't'] {
        assert!(!setup_exempt(state, current, None, None, None));
        assert!(!setup_exempt(
            state,
            current,
            Some(41),
            Some(43),
            Some((42, 100))
        ));
        assert!(!setup_exempt(state, current, None, None, Some((43, 101))));
        assert!(setup_exempt(state, current, Some(42), None, None));
        assert!(setup_exempt(state, current, None, Some(42), None));
        assert!(setup_exempt(state, current, None, None, Some(current)));
    }
    for state in ['Z', 'X'] {
        assert!(setup_exempt(state, current, None, None, None));
    }
}

#[test]
fn checkout_site_contract() {
    use cma_runtime::discard::checkout_site;
    assert_eq!(checkout_site(0, b"old", b"new"), Some(false));
    for index in [1, 2, usize::MAX] {
        assert_eq!(checkout_site(index, b"old", b"new"), None);
    }
    for index in [0, 1, 2] {
        assert_eq!(checkout_site(index, b"id", b"id"), Some(true));
    }
}

#[test]
fn isolation_source_contract() {
    use cma_runtime::discard::isolation_source;
    let permit = |historical, parts: Option<&[&[u8]]>| {
        isolation_source(historical, parts, b"notes", b"original")
    };
    assert!(permit(false, None));
    assert!(!permit(true, None));
    for historical in [true, false] {
        assert!(permit(historical, Some(&[b"notes"])));
        assert!(!permit(historical, Some(&[])));
        assert!(!permit(historical, Some(&[b"original"])));
        for stage in [b"preparing".as_slice(), b"removing"] {
            assert_eq!(
                permit(historical, Some(&[b".cma", stage, b"original"])),
                historical
            );
            assert!(!permit(historical, Some(&[b".cma", stage, b"notes"])));
            assert!(!permit(
                historical,
                Some(&[b".cma", stage, b"original", b"extra"])
            ));
            assert!(!permit(historical, Some(&[b"other", stage, b"original"])));
        }
        assert!(!permit(historical, Some(&[b".cma", b"other", b"original"])));
    }
}

#[test]
fn isolation_key_contract() {
    use cma_runtime::discard::isolation_key;
    let row: (&[u8], &[u8], &[u8]) = (b"op", b"a", b"name");
    assert!(isolation_key(row, row));
    assert!(!isolation_key(row, (b"op2", b"a", b"name")));
    assert!(!isolation_key(row, (b"op", b"b", b"name")));
    assert!(!isolation_key(row, (b"op", b"a", b"NAME")));
}

#[test]
fn marker_shape_contract() {
    use cma_runtime::discard::marker_shape;
    assert!(!marker_shape(false, 0));
    assert!(marker_shape(true, 0));
    assert!(marker_shape(true, 64));
    assert!(!marker_shape(true, 65));
    assert!(!marker_shape(true, u64::MAX));
}

#[test]
fn trash_digest_contract() {
    use cma_runtime::discard::trash_digest;
    let digest = [b'a'; 64];
    let mut foreign = digest;
    foreign[63] = b'b';
    assert!(trash_digest(&digest, &digest));
    assert!(!trash_digest(&digest, &foreign));
    assert!(!trash_digest(&digest[..63], &digest[..63]));
    assert!(!trash_digest(&[b'a'; 65], &[b'a'; 65]));
}

#[test]
fn home_binding_plan_contract() {
    use cma_runtime::home_binding::{
        plan_home_binding, HomeBindingObservation as Observation, HomeBindingStep as Step,
    };
    assert_eq!(
        plan_home_binding::<()>(Observation::Configuration { bound: false }),
        Step::Unbound
    );
    assert_eq!(
        plan_home_binding::<()>(Observation::Configuration { bound: true }),
        Step::ReadBinding
    );
    assert_eq!(
        plan_home_binding(Observation::Binding(Some(17)),),
        Step::Reuse(17)
    );
    assert_eq!(
        plan_home_binding::<()>(Observation::Binding(None)),
        Step::InspectInstallation
    );
    assert_eq!(
        plan_home_binding::<()>(Observation::Installation { present: true }),
        Step::Refuse
    );
    assert_eq!(
        plan_home_binding::<()>(Observation::Installation { present: false }),
        Step::InspectDirectory
    );
    assert_eq!(
        plan_home_binding::<()>(Observation::Directory {
            uninitialized: true
        }),
        Step::Create
    );
    assert_eq!(
        plan_home_binding::<()>(Observation::Directory {
            uninitialized: false
        }),
        Step::Refuse
    );
}

#[test]
fn initial_binding_identity_contract() {
    use cma_runtime::home_binding::initial_binding_matches;
    let expected = (2, "sandbox-a", "home-a", 1);
    assert!(initial_binding_matches(Some((expected, false)), expected));
    assert!(!initial_binding_matches(None, expected));
    assert!(!initial_binding_matches(Some((expected, true)), expected));
    for wrong in [
        (1, "sandbox-a", "home-a", 1),
        (2, "sandbox-b", "home-a", 1),
        (2, "sandbox-a", "home-b", 1),
        (2, "sandbox-a", "home-a", 2),
    ] {
        assert!(!initial_binding_matches(Some((wrong, false)), expected));
    }
}

#[test]
fn workspace_receipt_path_contract() {
    use cma_runtime::workspace_receipt_path::workspace_receipt_path;

    let home: &[&[u8]] = &[b"/", b"home", b"cma"];
    assert!(workspace_receipt_path(
        home,
        b"project",
        &[b"/", b"home", b"cma", b"project"]
    ));
    for wrong in [
        &[b"/".as_slice(), b"home", b"cma", b"other"][..],
        &[b"/".as_slice(), b"home", b"else", b"project"][..],
        &[b"home".as_slice(), b"cma", b"project"][..],
        &[b"/".as_slice(), b"home", b"cma", b"project", b"nested"][..],
    ] {
        assert!(!workspace_receipt_path(home, b"project", wrong));
    }
}

#[test]
fn workspace_receipt_source_contract() {
    use cma_runtime::admission::SourceCommit;
    use cma_runtime::workspace_receipt_path::{
        workspace_receipt_source, WorkspaceReceiptSource::*,
    };
    let public = workspace_receipt_source(PublicRepositorySnapshot(b"requested"));
    assert!(matches!(public, SourceCommit::Public(commit) if commit == b"requested"));
    assert!(matches!(
        workspace_receipt_source(RepositorySnapshot),
        SourceCommit::Snapshot
    ));
    assert!(matches!(
        workspace_receipt_source(Init),
        SourceCommit::Absent
    ));
    assert!(matches!(
        workspace_receipt_source(Clone),
        SourceCommit::Absent
    ));
}

#[test]
fn platform_route_path_contract() {
    use cma_runtime::upstream_route::{platform_path, PlatformPath};
    assert!(matches!(
        platform_path("/api/v1/proxy/s/inventory/items/v3", Some("page=2")),
        PlatformPath::Selected {
            named: true,
            selector: b"inventory",
            suffix: b"items/v3",
            query: Some("page=2")
        }
    ));
    assert!(matches!(
        platform_path("/proxy/catalog", None),
        PlatformPath::Selected {
            named: false,
            selector: b"catalog",
            suffix: b"",
            query: None
        }
    ));
    assert!(matches!(
        platform_path("/models", None),
        PlatformPath::Ordinary
    ));
    assert!(matches!(
        platform_path("/%6dodels", None),
        PlatformPath::Unproved
    ));
    assert!(matches!(
        platform_path("/proxy/g/../hidden", None),
        PlatformPath::Ordinary
    ));
}

#[test]
fn platform_route_selection_contract() {
    use cma_runtime::upstream_route::{select_platform_service, PlatformService};

    let github = ("gh-catalog", "gh-service");
    let row = PlatformService {
        slug: "inventory",
        service_id: "inventory-service",
        catalog: None,
    };
    let picked = select_platform_service(b"inventory", true, github, &[row]).unwrap();
    assert_eq!(
        (picked.path_prefix, picked.identity, picked.service_id),
        (
            b"/api/v1/proxy/s/".as_slice(),
            "inventory",
            "inventory-service"
        )
    );
    assert!(select_platform_service(b"inventory", true, github, &[row, row]).is_none());
    let with_catalog = PlatformService {
        catalog: Some("inventory-catalog"),
        ..row
    };
    let picked =
        select_platform_service(b"inventory-service", false, github, &[with_catalog]).unwrap();
    assert_eq!(
        (picked.path_prefix, picked.identity, picked.service_id),
        (
            b"/api/v1/proxy/".as_slice(),
            "inventory-catalog",
            "inventory-service"
        )
    );
    let picked = select_platform_service(b"api-github", true, github, &[]).unwrap();
    assert_eq!((picked.identity, picked.service_id), github);
}

#[test]
fn managed_query_pair_contract() {
    use cma_runtime::upstream_route::managed_query_pair;
    assert_eq!(
        managed_query_pair(&[], "bound-service"),
        Some(("_nyxid_via", "bound-service"))
    );
    assert_eq!(
        managed_query_pair(&[b"q", b"_nyxid_via"], "bound-service"),
        None
    );
    assert_eq!(
        managed_query_pair(&[b"_nyxid_via", b"q"], "bound-service"),
        None
    );
    assert_eq!(
        managed_query_pair(&[b"_nyxid_via_more"], "bound-service"),
        Some(("_nyxid_via", "bound-service"))
    );
}

#[test]
fn platform_endpoint_contract() {
    use cma_runtime::upstream_route::{platform_endpoint, PlatformSelection};
    let selected = PlatformSelection {
        path_prefix: b"/api/v1/proxy/s/",
        identity: "inventory",
        service_id: "inventory-service",
    };
    let (base, endpoint) = platform_endpoint(b"/services", &selected, b"items/7", Some(b"q=a%20b"));
    assert_eq!(base, b"/services/api/v1/proxy/s/inventory");
    assert_eq!(endpoint, b"/items/7?q=a%20b");
    assert_eq!(platform_endpoint(b"", &selected, b"", None).1, b"/");
}


#[test]
fn stored_fence_defaults_only_for_a_missing_row() {
    use cma_runtime::enforcement::read_stored_fence;

    assert_eq!(read_stored_fence(None), Some(0));
    for malformed in [b"".as_slice(), &[1], &[0; 8], &[1; 9]] {
        assert_eq!(read_stored_fence(Some(malformed)), None);
    }
    assert_eq!(read_stored_fence(Some(&7u64.to_be_bytes())), Some(7));
}

#[path = "boundary/ledger_admission.rs"]
mod ledger_admission;

#[test]
fn retained_slot_plan_contract() {
    use cma_runtime::retained_exclusions::retained_slot_plan;

    assert_eq!(
        retained_slot_plan(&[b"z", b"a", b"z"]),
        Some(vec![
            (
                b".codex/tmp/arg0".as_slice(),
                b"".as_slice(),
                b"".as_slice()
            ),
            (
                b".cma/agents/".as_slice(),
                b"z".as_slice(),
                b"/home/tmp/arg0".as_slice()
            ),
            (
                b".cma/agents/".as_slice(),
                b"a".as_slice(),
                b"/home/tmp/arg0".as_slice()
            ),
            (
                b".cma/agents/".as_slice(),
                b"z".as_slice(),
                b"/home/tmp/arg0".as_slice()
            ),
        ]),
    );
    assert!(retained_slot_plan(&[b"z", b"."]).is_none());
    assert!(retained_slot_plan(&[b""]).is_none());
}

#[test]
fn retained_expansion_plan_contract() {
    use cma_runtime::retained_exclusions::retained_expansion_plan;

    let base = b".codex/tmp/arg0".as_slice();
    let agent = b".cma/agents/slot/home/tmp/arg0".as_slice();
    let unrelated = b"project/tmp/arg0".as_slice();
    let none = b"".as_slice();
    assert_eq!(
        retained_expansion_plan(&[base, agent, unrelated]),
        vec![
            (base, none, none),
            (base, b"-linux".as_slice(), none),
            (agent, none, none),
            (agent, b"-linux".as_slice(), none),
            (unrelated, none, none),
        ],
    );
}

#[test]
fn archive_exclusion_bytes_contract() {
    use cma_runtime::retained_exclusions::archive_exclusion_bytes;
    assert_eq!(
        archive_exclusion_bytes((b".cma/agents/", b"agent", b"/home/tmp/arg0")),
        b".cma/agents/agent/home/tmp/arg0",
    );
    assert_eq!(
        archive_exclusion_bytes((b".codex/tmp/arg0", b"-linux", b"")),
        b".codex/tmp/arg0-linux"
    );
}

#[test]
fn archive_exclusion_sequence_contract() {
    use cma_runtime::retained_exclusions::archive_exclusion_sequence;

    let entries = [
        (b"z".as_slice(), b"/".as_slice(), b"1".as_slice()),
        (b"a", b"", b""),
    ];
    assert_eq!(
        archive_exclusion_sequence(&entries),
        [b"z/1".to_vec(), b"a".to_vec()],
    );
    assert!(archive_exclusion_sequence(&[]).is_empty());
}

#[test]
fn archive_path_order_contract() {
    use cma_runtime::retained_exclusions::archive_path_precedes;

    assert!(archive_path_precedes(b"agent", b"agent-linux"));
    assert!(archive_path_precedes(b"agent-a", b"agent-z"));
    assert!(!archive_path_precedes(b"agent", b"agent"));
    assert!(!archive_path_precedes(b"agent-z", b"agent-a"));
    assert!(!archive_path_precedes(b"agent-linux", b"agent"));
}

#[test]
fn archive_output_contract() {
    use cma_runtime::retained_exclusions::checked_archive_output;

    let input = [b"z".to_vec(), b"aa".to_vec(), b"a".to_vec(), b"a".to_vec()];
    let output = vec![b"a".to_vec(), b"aa".to_vec(), b"z".to_vec()];
    assert_eq!(
        checked_archive_output(&input, output.clone(), &[2, 1, 0, 0]),
        Some(output.clone()),
    );
    assert_eq!(
        checked_archive_output(&[], Vec::new(), &[]),
        Some(Vec::new())
    );
    assert_eq!(
        checked_archive_output(&input, output.clone(), &[2, 1, 0]),
        None
    );
    assert_eq!(
        checked_archive_output(&input, output.clone(), &[2, 1, 0, 1]),
        None
    );
    assert_eq!(
        checked_archive_output(&input, output[1..].to_vec(), &[1, 0, 2, 2]),
        None
    );
    assert_eq!(
        checked_archive_output(
            &input,
            vec![b"a".to_vec(), b"aa".to_vec(), b"x".to_vec(), b"z".to_vec()],
            &[3, 1, 0, 0],
        ),
        None,
    );
    assert_eq!(
        checked_archive_output(
            &input,
            vec![b"a".to_vec(), b"a".to_vec(), b"aa".to_vec(), b"z".to_vec()],
            &[3, 2, 0, 1],
        ),
        None,
    );
    assert_eq!(
        checked_archive_output(
            &input,
            vec![b"z".to_vec(), b"a".to_vec(), b"aa".to_vec()],
            &[0, 2, 1, 1],
        ),
        None,
    );
}

#[path = "boundary/journal_operation.rs"]
mod journal_operation;
#[path = "boundary/journal_receipt.rs"]
mod journal_receipt;
