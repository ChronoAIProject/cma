use cma_sandbox_adapter::hosted_managed_context_policy::*;

#[test]
fn context_binding_requires_every_present_source_and_binding() {
    assert!(context_binding_owned(true, Some(true), None, None));
    assert!(!context_binding_owned(false, Some(true), None, None));
    assert!(!context_binding_owned(true, None, None, None));
    let valid = ContextSourceOwner { source: true, binding: Some(true) };
    assert!(context_binding_owned(true, Some(true), Some(valid), Some(valid)));
    for invalid in [
        ContextSourceOwner { source: false, ..valid },
        ContextSourceOwner { binding: None, ..valid },
        ContextSourceOwner { binding: Some(false), ..valid },
    ] {
        assert!(!context_binding_owned(true, Some(true), Some(invalid), Some(valid)));
        assert!(!context_binding_owned(true, Some(true), Some(valid), Some(invalid)));
    }
}

#[test]
fn managed_status_receipt_and_write_are_exact() {
    for identity in [false, true] {
        for filesystem in [false, true] {
            for credential in [false, true] {
                for restoring in [false, true] {
                    assert_eq!(managed_status_ready(identity, filesystem, credential, restoring),
                        identity && filesystem && credential && !restoring);
                }
            }
        }
    }
    for seq in [0, 1, u64::MAX] {
        for matches in [None, Some(false), Some(true)] {
            assert_eq!(managed_receipt_gate(seq, matches), seq > 0 && matches == Some(true));
        }
    }
    for path in [false, true] {
        for digest in [None, Some(false), Some(true)] {
            for bytes in [None, Some(false), Some(true)] {
                assert_eq!(managed_instruction_write_matches(path, digest, bytes),
                    path && digest == Some(true) && bytes == Some(true));
            }
        }
    }
}

#[test]
fn guidance_checks_original_bytes_and_complete_history() {
    let safe = b"first".as_slice();
    let nul = b"next\0".as_slice();
    assert!(!managed_guidance_allowed(b""));
    assert!(managed_guidance_allowed(&vec![b'x'; 16 * 1024]));
    assert!(!managed_guidance_allowed(&vec![b'x'; 16 * 1024 + 1]));
    assert!(managed_guidance_history_allowed(0, &[]));
    assert!(managed_guidance_history_allowed(8, &[safe; 8]));
    assert!(!managed_guidance_history_allowed(9, &[safe; 9]));
    assert!(!managed_guidance_history_allowed(2, &[safe, nul]));
    assert!(!managed_guidance_history_allowed(3, &[safe, safe]));
}

#[test]
fn guidance_size_preserves_separator_and_exact_limit() {
    assert_eq!(managed_guidance_size(16384, 16382), Some(32768));
    assert_eq!(managed_guidance_size(16384, 16383), None);
    assert_eq!(managed_guidance_size(16384, 0), Some(16384));
    assert_eq!(managed_guidance_size(usize::MAX, 1), None);
}

#[test]
fn prefix_matching_requires_exact_bytes_and_separator() {
    assert_eq!(managed_prefix_offset(b"abc",b"abc"),Some(3));
    assert_eq!(managed_prefix_offset(b"abc\n\nowner",b"abc"),Some(5));
    assert_eq!(managed_prefix_offset(b"abcz",b"abc"),None);
    assert_eq!(managed_prefix_offset(b"abc\nowner",b"abc"),None);
    assert_eq!(managed_prefix_offset(b"abx\n\nowner",b"abc"),None);
    assert_eq!(managed_prefix_offset("é\n\nowner".as_bytes(),"é".as_bytes()),Some(4));
}

#[test]
fn prefix_selection_checks_complete_roster_and_last_tie() {
    assert_eq!(managed_prefix_selection(&[]),None);
    assert_eq!(managed_prefix_selection(&[None,None]),None);
    assert_eq!(managed_prefix_selection(&[Some(1),None,Some(3)]),Some(2));
    assert_eq!(managed_prefix_selection(&[Some(3),Some(1),Some(3)]),Some(2));
    assert_eq!(managed_prefix_selection(&[Some(3),Some(1),None]),Some(0));
}

#[test]
fn goal_probe_requires_exact_response_and_unchanged_runtime() {
    assert!(managed_goal_receipt_matches(Some(3),true,Some("s"),"s",true));
    assert!(!managed_goal_receipt_matches(None,true,Some("s"),"s",true));
    assert!(!managed_goal_receipt_matches(Some(4),true,Some("s"),"s",true));
    assert!(!managed_goal_receipt_matches(Some(3),false,Some("s"),"s",true));
    assert!(!managed_goal_receipt_matches(Some(3),true,None,"s",true));
    assert!(!managed_goal_receipt_matches(Some(3),true,Some("other"),"s",true));
    assert!(!managed_goal_receipt_matches(Some(3),true,Some("s"),"s",false));
    for receipt in [false,true] {
        for status in [None,Some(false),Some(true)] {
            assert_eq!(managed_goal_stable(receipt,status),receipt && status==Some(true));
        }
    }
}

#[test]
fn tool_authority_requires_the_unique_matching_source() {
    use ContextToolAuthority::*;
    for access in [false,true] {
        for provider in [false,true] {
            for installed in [None,Some(Access),Some(Provider)] {
                let expected = match (access,provider,installed) {
                    (true,false,None|Some(Access)) => Some(Access),
                    (false,true,None|Some(Provider)) => Some(Provider),
                    _ => None,
                };
                assert_eq!(context_tool_authority(access,provider,installed),expected);
            }
        }
    }
}

#[test]
fn tool_selection_requires_exactly_one_observed_descriptor() {
    assert_eq!(managed_unique_tool(&[]),None);
    assert_eq!(managed_unique_tool(&[false,false]),None);
    assert_eq!(managed_unique_tool(&[false,true,false]),Some(1));
    assert_eq!(managed_unique_tool(&[true,false,true]),None);
    assert_eq!(managed_unique_tool(&[false,false,true]),Some(2));
}

#[test]
fn strict_goal_reserves_only_the_two_original_identity_fields() {
    assert_eq!(managed_goal_identity_bytes(true, 7, 5), Some(12));
    assert_eq!(managed_goal_identity_bytes(true, usize::MAX, 0), Some(usize::MAX));
    assert_eq!(managed_goal_identity_bytes(true, usize::MAX, 1), None);
    assert_eq!(managed_goal_identity_bytes(false, usize::MAX, 1), Some(0));
}

#[test]
fn only_strict_malformed_source_is_remapped() {
    use cma_sandbox_contract::ingress_budget::{admitted_error::AdmittedError, AdmissionRefusal};
    let malformed = AdmissionRefusal::InvalidPlan { phase: "admitted source JSON" };
    assert!(matches!(
        managed_goal_decode_error(true, AdmittedError::<usize>::Refused(malformed)),
        AdmittedError::Unsupported("retained native goal state does not permit transport refresh")
    ));
    assert!(matches!(
        managed_goal_decode_error(false, AdmittedError::<usize>::Refused(malformed)),
        AdmittedError::Refused(observed) if observed == malformed
    ));
    for other in [
        AdmissionRefusal::InvalidPlan { phase: "retained goal inspection" },
        AdmissionRefusal::AtCapacity { phase: "admitted source JSON" },
    ] {
        assert!(matches!(
            managed_goal_decode_error(true, AdmittedError::<usize>::Refused(other)),
            AdmittedError::Refused(observed) if observed == other
        ));
    }
    assert!(matches!(
        managed_goal_decode_error(true, AdmittedError::Adapter(17u64)),
        AdmittedError::Adapter(17)
    ));
}

#[test]
fn instruction_reply_accepts_only_the_requested_operation() {
    use cma_runtime_wire::wire::WireOperation;
    let read = WireOperation::ReadAgentFile;
    let write = WireOperation::WriteAgentFile;
    for (observed, expected) in [
        (InstructionReplyObservation::Failure(read), InstructionReplyRoute::Failure),
        (InstructionReplyObservation::Failure(write), InstructionReplyRoute::Unexpected),
        (InstructionReplyObservation::Frame(Some(read)), InstructionReplyRoute::Continue),
        (InstructionReplyObservation::Frame(Some(write)), InstructionReplyRoute::Unexpected),
        (InstructionReplyObservation::Frame(None), InstructionReplyRoute::Unexpected),
    ] {
        assert_eq!(instruction_reply_route(read, observed), expected);
    }
}

#[test]
fn instruction_decode_capacity_counts_complete_and_partial_quartets() {
    for bytes in [0, 1, 2, 3, 4, 5, 32_768, 43_692, usize::MAX] {
        assert_eq!(instruction_decode_capacity(bytes), bytes.div_ceil(4) * 3);
    }
}

#[test]
fn explicit_tool_transport_precedes_installed() {
    assert_eq!(context_transport_selection(Some(7u64), Some(9u64)), Some(7));
    assert_eq!(context_transport_selection(None, Some(9u64)), Some(9));
    assert_eq!(context_transport_selection(Some(7u64), None), Some(7));
    assert_eq!(context_transport_selection(None::<u64>, None), None);
}

#[test]
fn only_rejected_tool_errors_change_category() {
    use cma_sandbox_contract::error::AdapterError;
    let refusal = AdapterError::Rejected("provider refusal".into());
    assert_eq!(
        context_tool_refusal(Some(&refusal)),
        Some("retained tool transport authority refused maintenance")
    );
    assert_eq!(context_tool_refusal(None), None);
    for error in [
        AdapterError::AccessRevoked,
        AdapterError::Unavailable("provider unavailable".into()),
        AdapterError::Unsupported("provider unavailable".into()),
    ] {
        assert_eq!(context_tool_refusal(Some(&error)), None);
    }
}
