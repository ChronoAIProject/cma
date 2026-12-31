#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_session_validation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_BYTES: usize = 1_024;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Missing,
    Invalid,
}

impl Refusal {
    // formal: no decision — Render the fixed distinct message of each unit variant.
    pub fn reason(self) -> &'static str {
        match self {
            Self::Missing => "bridge named no conversation",
            Self::Invalid => "bridge returned an invalid conversation identifier",
        }
    }
}

// Rule — Admit a nonempty session of at most 1,024 UTF-8 bytes with no Unicode control scalar.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures acp_session_identity_rule(session, result)))]
pub fn validate(session: &str) -> Result<(), Refusal> {
    let length = session.as_bytes().len();
    if length == 0 || length > MAX_BYTES {
        return Err(Refusal::Invalid);
    }
    let mut chars = session.chars();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost mut read = Seq::<char>::empty(); }

    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            length == session.spec_bytes().len(),
            1 <= length <= MAX_BYTES,
            read + vstd::std_specs::iter::IteratorSpec::remaining(&chars) =~= session@,
            forall |i: int| 0 <= i < read.len() ==> !acp_control_character(#[trigger] read[i]),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&chars).len(),
    ))]
    loop {
        let Some(value) = chars.next() else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(vstd::std_specs::iter::IteratorSpec::remaining(&chars).len() == 0);
                assert(read =~= session@);
                assert forall |i: int| 0 <= i < session@.len()
                    implies !acp_control_character(#[trigger] session@[i]) by {
                    assert(read[i] == session@[i]);
                };
            }
            return Ok(());
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(session@[read.len() as int] == value); }
        // Rust char::is_control is Unicode Cc, the C0 and C1 ranges in https://www.unicode.org/Public/17.0.0/ucd/UnicodeData.txt.
        let scalar = value as u32;
        if scalar < 0x20 || (0x7f <= scalar && scalar <= 0x9f) {
            return Err(Refusal::Invalid);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { read = read.push(value); }
    }
}

// Rule — Preserve the original session string and apply native validation only to bounded replies.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures acp_session_projection_rule(session, bounded, result)))]
pub fn project_session(session: Option<&str>, bounded: bool) -> Result<&str, Refusal> {
    let Some(session) = session else {
        return Err(Refusal::Missing);
    };
    if bounded {
        validate(session)?;
    }
    Ok(session)
}
