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
