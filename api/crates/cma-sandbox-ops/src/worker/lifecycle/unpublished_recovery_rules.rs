//! Dispatch of the original quiescence receipt.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("unpublished_recovery_rules_spec.rs");

// Rule — A stored quiescence receipt closes the provider path before any live read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unsettled_recovery_rule(receipt, result)))]
pub fn unsettled_recovery<T>(receipt: Option<&T>) -> bool {
    receipt.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RecoveryReceiptRoute<'a> {
    Nonexecuting,
    BootBound(&'a str),
}

// Rule — A present recorded boot selects boot-bound verification with the original boot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_receipt_route_rule(boot, result)))]
pub fn recovery_receipt_route(boot: Option<&str>) -> RecoveryReceiptRoute<'_> {
    match boot {
        Some(boot) => RecoveryReceiptRoute::BootBound(boot),
        None => RecoveryReceiptRoute::Nonexecuting,
    }
}

// Rule — Select the first 300 non-control Unicode scalars in their original order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_diagnostic_chars_rule(detail, result@)))]
pub fn recovery_diagnostic_chars(detail: &str) -> Vec<char> {
    let mut chars = detail.chars();
    let mut selected = Vec::new();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            selected@.len() <= 300,
            (selected@ + recovery_visible_chars(chars.remaining())) =~= recovery_visible_chars(detail@),
        decreases chars.remaining().len(),
    ))]
    while selected.len() < 300 {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! {
            let ghost previous = chars.remaining();
            let ghost prefix = selected@;
        }
        let Some(character) = chars.next() else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(previous =~= Seq::<char>::empty());
                assert(recovery_visible_chars(previous) =~= Seq::<char>::empty());
                let visible = recovery_visible_chars(detail@);
                assert(selected@ =~= visible);
                assert(visible.take(visible.len() as int) =~= visible);
            }
            return selected;
        };
        // Unicode General Category Cc, UnicodeData.txt. https://www.unicode.org/Public/UCD/latest/ucd/UnicodeData.txt
        if !(character <= '\u{1f}' || ('\u{7f}' <= character && character <= '\u{9f}')) {
            selected.push(character);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            reveal_with_fuel(recovery_visible_chars, 2);
            assert(previous.first() == character);
            assert(previous.drop_first() =~= chars.remaining());
            assert((selected@ + recovery_visible_chars(chars.remaining())) =~=
                (prefix + recovery_visible_chars(previous)));
        }
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(recovery_visible_chars(detail@).take(300) =~= selected@);
    }
    selected
}
