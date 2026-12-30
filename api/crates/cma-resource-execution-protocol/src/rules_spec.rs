use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn size_result(length: usize, result: ProtocolResult<()>) -> bool {
    result == if length <= 32768 { Ok(()) } else { Err(ProtocolError::Capacity) }
}

#[verifier::prophetic]
pub open spec fn bounded_result<T, E, F: FnOnce() -> Result<T, E>>(
    length: usize, decode: F, result: ProtocolResult<T>,
) -> bool {
    if length > 32768 {
        result == Err(ProtocolError::Capacity)
    } else {
        exists|parsed: Result<T, E>| #[trigger] decode.ensures((), parsed)
            && decoded_result(length, parsed, result)
    }
}

pub open spec fn decoded_result<T, E>(
    length: usize, parsed: Result<T, E>, result: ProtocolResult<T>,
) -> bool {
    result == if length > 32768 {
        Err(ProtocolError::Capacity)
    } else {
        match parsed {
            Ok(value) => Ok(value),
            Err(_) => Err(ProtocolError::InvalidIdentity),
        }
    }
}

pub open spec fn hex_prefix(bytes: Seq<u8>, end: int) -> bool {
    forall|i: int| 0 <= i < end ==> (48 <= #[trigger] bytes[i] <= 57 || 97 <= bytes[i] <= 102)
}

pub open spec fn digest_result(bytes: Seq<u8>, result: ProtocolResult<()>) -> bool {
    result == if bytes.len() == 64 && hex_prefix(bytes, 64) {
        Ok(())
    } else {
        Err(ProtocolError::InvalidIdentity)
    }
}

pub open spec fn digest_input_result(value: &str, result: ProtocolResult<&str>) -> bool {
    let bytes = value.spec_bytes();
    if bytes.len() == 64 && hex_prefix(bytes, 64) {
        result.is_ok() && result->Ok_0@ == value@
    } else {
        result == Err(ProtocolError::InvalidIdentity)
    }
}

pub open spec fn revision_result(share: u64, policy: u64, result: ProtocolResult<()>) -> bool {
    result == if share <= policy { Ok(()) } else { Err(ProtocolError::InvalidIdentity) }
}

#[verifier::prophetic]
pub open spec fn closing_comparisons_available<C, S, FC: FnOnce(C) -> bool, FS: FnOnce(S, S) -> bool>(
    binding: ClosingBinding<C, S>, granted_family: Option<S>, channel_matches: FC, family_matches: FS,
) -> bool {
    match (binding, granted_family) {
        (ClosingBinding::Channel { authority, .. }, _) => channel_matches.requires((authority,)),
        (ClosingBinding::Share { family, .. }, Some(granted)) => family_matches.requires((family, granted)),
        (ClosingBinding::Share { .. }, None) => true,
    }
}

#[verifier::prophetic]
pub open spec fn closing_binding_result<C, S, FC: FnOnce(C) -> bool, FS: FnOnce(S, S) -> bool>(
    binding: ClosingBinding<C, S>, granted_family: Option<S>, channel_matches: FC, family_matches: FS,
    result: Option<(bool, Generation)>,
) -> bool {
    match binding {
        ClosingBinding::Channel { authority, watermark } => result.is_some()
            && result->Some_0.1 == watermark && channel_matches.ensures((authority,), result->Some_0.0),
        ClosingBinding::Share { family, watermark } => match granted_family {
            None => result.is_none(),
            Some(granted) => result.is_some() && result->Some_0.1 == watermark
                && family_matches.ensures((family, granted), result->Some_0.0),
        },
    }
}

pub open spec fn closing_result(closing: Option<(bool, Generation)>, result: ProtocolResult<Generation>) -> bool {
    result == if closing.is_some() && closing->Some_0.0 {
        Ok(closing->Some_0.1)
    } else {
        Err(ProtocolError::EvidenceMismatch)
    }
}

pub open spec fn sender_result(matches: bool, result: ProtocolResult<()>) -> bool {
    result == if matches { Ok(()) } else { Err(ProtocolError::AudienceMismatch) }
}

pub open spec fn evidence_result(matches: bool, result: ProtocolResult<()>) -> bool {
    result == if matches { Ok(()) } else { Err(ProtocolError::EvidenceMismatch) }
}

pub open spec fn request_refusal(sender_matches: bool, retained_matches: bool) -> Option<ProtocolError> {
    if !sender_matches {
        Some(ProtocolError::AudienceMismatch)
    } else if !retained_matches {
        Some(ProtocolError::EvidenceMismatch)
    } else {
        None
    }
}

#[verifier::prophetic]
pub open spec fn request_callbacks_ready<R: FnOnce() -> bool, C: FnOnce() -> ProtocolResult<Generation>>(
    sender_matches: bool, retained: R, closing: C,
) -> bool {
    &&& sender_matches ==> retained.requires(())
    &&& sender_matches && retained.ensures((), true) ==> closing.requires(())
}

#[verifier::prophetic]
pub open spec fn request_evidence_result<R: FnOnce() -> bool, C: FnOnce() -> ProtocolResult<Generation>>(
    sender_matches: bool, retained: R, closing: C, result: ProtocolResult<Generation>,
) -> bool {
    if !sender_matches {
        result == Err(ProtocolError::AudienceMismatch)
    } else {
        exists|matches: bool| #[trigger] retained.ensures((), matches)
            && match request_refusal(sender_matches, matches) {
                Some(error) => result == Err(error),
                None => closing.ensures((), result),
            }
    }
}

pub open spec fn fence_result(
    durable: u64, closing: u64, recorded: u64, barrier: u64, stop: u64, closed: bool,
    result: ProtocolResult<()>,
) -> bool {
    result == if closed && barrier < stop && barrier == recorded && closing == durable {
        Ok(())
    } else {
        Err(ProtocolError::EvidenceMismatch)
    }
}

pub open spec fn id_shape_result(blank: bool, length: usize, result: ProtocolResult<()>) -> bool {
    result == if !blank && length <= 128 { Ok(()) } else { Err(ProtocolError::InvalidIdentity) }
}

pub open spec fn id_control_result(has_control: bool, result: ProtocolResult<()>) -> bool {
    result == if has_control { Err(ProtocolError::InvalidIdentity) } else { Ok(()) }
}

pub open spec fn opaque_id_outcome(
    blank: bool, length: usize, has_control: bool, result: ProtocolResult<()>,
) -> bool {
    result == if blank || length > 128 || has_control {
        Err(ProtocolError::InvalidIdentity)
    } else {
        Ok(())
    }
}

#[verifier::prophetic]
pub open spec fn id_scan_ready<F: FnOnce() -> bool>(blank: bool, length: usize, scan: F) -> bool {
    !blank && length <= 128 ==> scan.requires(())
}

#[verifier::prophetic]
pub open spec fn opaque_id_result<F: FnOnce() -> bool>(
    blank: bool, length: usize, scan: F, result: ProtocolResult<()>,
) -> bool {
    if blank || length > 128 {
        opaque_id_outcome(blank, length, false, result)
    } else {
        exists|has_control: bool| #[trigger] scan.ensures((), has_control)
            && opaque_id_outcome(blank, length, has_control, result)
    }
}

pub open spec fn opaque_control(scalar: char) -> bool {
    let code = scalar as u32;
    code < 32 || 127 <= code < 160
}

pub open spec fn opaque_nonblank(text: Seq<char>, end: int) -> bool {
    exists|i: int| 0 <= i < end && !(#[trigger] text[i]).is_whitespace()
}

pub open spec fn opaque_has_control(text: Seq<char>, end: int) -> bool {
    exists|i: int| 0 <= i < end && opaque_control(#[trigger] text[i])
}

pub open spec fn opaque_text_prefix(
    text: Seq<char>,
    rest: Seq<char>,
    nonblank: bool,
    has_control: bool,
) -> bool {
    let consumed = text.len() - rest.len();
    &&& 0 <= consumed <= text.len()
    &&& rest =~= text.skip(consumed)
    &&& nonblank == opaque_nonblank(text, consumed)
    &&& has_control == opaque_has_control(text, consumed)
}

pub open spec fn opaque_text_result(value: &str, result: ProtocolResult<&str>) -> bool {
    let text = value@;
    if value.spec_bytes().len() <= 128 && opaque_nonblank(text, text.len() as int)
        && !opaque_has_control(text, text.len() as int)
    {
        result.is_ok() && result->Ok_0@ == text
    } else {
        result == Err(ProtocolError::InvalidIdentity)
    }
}

pub open spec fn generation_decode_result<E>(
    decoded: Result<u64, E>,
    result: Result<ProtocolResult<Generation>, E>,
) -> bool {
    match decoded {
        Err(error) => result == Err(error),
        Ok(value) => result.is_ok() && super::generation_result(value, result->Ok_0),
    }
}

#[verifier::prophetic]
pub open spec fn identity_error_converter_ready<E, F: FnOnce(ProtocolError) -> E>(
    custom: F,
) -> bool {
    forall|error: ProtocolError| #[trigger] custom.requires((error,))
}

#[verifier::prophetic]
pub open spec fn identity_decode_outcome<T, E, F: FnOnce(ProtocolError) -> E>(
    decoded: Result<ProtocolResult<T>, E>,
    custom: F,
    result: Result<T, E>,
) -> bool {
    match decoded {
        Err(error) => result == Err(error),
        Ok(Ok(value)) => result == Ok(value),
        Ok(Err(error)) => result.is_err() && custom.ensures((error,), result->Err_0),
    }
}

pub open spec fn identity_expectation_text(expected: &IdentityExpectation, text: &str) -> bool {
    text@ == expected.0@
}

pub open spec fn diagnostic_text_rule(diagnostic: Diagnostic, text: &str) -> bool {
    match diagnostic {
        Diagnostic::OpaqueIdDebug => text@ == "OpaqueId([redacted])"@,
        Diagnostic::OpaqueIdExpected => text@ == "a bounded opaque identifier"@,
        Diagnostic::DigestDebug => text@ == "Digest([redacted])"@,
        Diagnostic::DigestExpected => text@ == "a lowercase SHA-256 digest"@,
    }
}

}
