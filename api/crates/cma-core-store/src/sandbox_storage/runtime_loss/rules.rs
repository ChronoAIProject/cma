//! Pure decisions of the write that follows the loss of a Sandbox runtime.

use cma_sandbox_domain::lease::MajorOpKind;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LossReplacement {
    Stored,
    /// The fence of the row decides why nothing matched.
    ReadFence,
    Stale,
    Superseded,
}

/// Rule — One matched row is the stored loss, and its fence is not read again. After a miss, a fence that another operation has taken is stale, and every other row is superseded.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures loss_replacement_rule(matched, stale, end)))]
pub fn loss_replacement(matched: u64, stale: Option<bool>) -> LossReplacement {
    if matched == 1 {
        return LossReplacement::Stored;
    }
    match stale {
        None => LossReplacement::ReadFence,
        Some(true) => LossReplacement::Stale,
        Some(false) => LossReplacement::Superseded,
    }
}

/// Rule — Only the lease of a revive counts as a revive in flight. No other operation does, and neither does an absent one.
#[cfg_attr(verus_keep_ghost, verus_spec(revive => ensures revive_in_flight_rule(operation, revive)))]
pub fn revive_in_flight<L>(operation: Option<(MajorOpKind, L)>) -> Option<L> {
    match operation {
        Some((MajorOpKind::ReviveSandbox, lease)) => Some(lease),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaseColumn<L> {
    /// The write leaves the column as it is.
    Omitted,
    /// The write stores this lease. No lease is stored as null.
    Set(Option<L>),
}

/// Rule — The operation lease is written only when the write changes it. Then the column gets exactly the new lease, or null when the operation has ended.
#[cfg_attr(verus_keep_ghost, verus_spec(column =>
    requires (current is Some && next is Some) ==> same.requires((current->0, next->0)),
    ensures lease_column_rule(current, next, same, column)
))]
pub fn lease_column<'a, L>(
    current: Option<&'a L>,
    next: Option<&'a L>,
    same: impl Fn(&L, &L) -> bool,
) -> LeaseColumn<&'a L> {
    match (current, next) {
        (None, None) => LeaseColumn::Omitted,
        (Some(old), Some(new)) if same(old, new) => LeaseColumn::Omitted,
        _ => LeaseColumn::Set(next),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReviveFacts {
    pub in_flight: bool,
    /// The provider keeps the storage and replaces only the process.
    pub retains_runtime: bool,
    pub suspended: bool,
    pub native_claim: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LossRevive {
    None,
    /// The revive continues the suspended runtime on its native claim.
    Retained,
    Direct,
}

/// Rule — A revive in flight is retained only when the loss keeps the runtime, the runtime is suspended and its native claim is kept. Every other revive in flight is direct.
#[cfg_attr(verus_keep_ghost, verus_spec(revive => ensures loss_revive_rule(facts, revive)))]
pub fn loss_revive(facts: ReviveFacts) -> LossRevive {
    if !facts.in_flight {
        return LossRevive::None;
    }
    if facts.retains_runtime && facts.suspended && facts.native_claim {
        return LossRevive::Retained;
    }
    LossRevive::Direct
}

/// What one write clears and binds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LossMarks {
    /// The write admits a revive. It clears the fields of the operation before it and binds the owner epoch.
    pub revives: bool,
    pub clears_image: bool,
    /// The write completes a retirement action and removes it.
    pub retires: bool,
}

/// Rule — An image is stored only for a revive in flight. A write without an image removes the old one. The fields of an earlier operation go only with a revive, and a retirement action goes only when this loss completes it.
#[cfg_attr(verus_keep_ghost, verus_spec(marks => ensures loss_marks_rule(revives, image, retires, marks)))]
pub fn loss_marks(revives: bool, image: bool, retires: bool) -> Option<LossMarks> {
    if image && !revives {
        return None;
    }
    Some(LossMarks {
        revives,
        clears_image: !image,
        retires,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirectRevive {
    pub epoch: Option<i64>,
    pub names_claim: bool,
}

/// Rule — A direct revive without an owner epoch stores none, never zero. It names a native claim only of a Home that is kept and has a receipt. `home` is whether it was released and whether it has a receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(revive => ensures direct_revive_rule(epoch, home, revive)))]
pub fn direct_revive(epoch: i64, home: Option<(bool, bool)>) -> DirectRevive {
    let names_claim = match home {
        Some((released, receipt)) => !released && receipt,
        None => false,
    };
    let epoch = if epoch == 0 { None } else { Some(epoch) };
    DirectRevive { epoch, names_claim }
}

/// One field that the write admitted.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdmittedField<'a> {
    pub name: &'a str,
    /// Whether the stored value is exactly the admitted one. `None` means that the row has no such field.
    pub stored: Option<bool>,
}

/// What the stored row shows of an admitted revive.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReviveRow<'a> {
    /// Every admitted field.
    pub fields: &'a [AdmittedField<'a>],
    /// For every field of the operation before it, whether the row still has it.
    pub reset_present: &'a [bool],
}

/// Rule — A write that admitted a revive is confirmed only by a stored row that holds the exact value of every admitted field and no field of the operation before it. Only the field `record` is left to the caller. A write without a revive needs no such row.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures revive_confirmed_rule(admitted, row, confirmed)))]
pub fn revive_confirmed(admitted: bool, row: Option<ReviveRow<'_>>) -> bool {
    if !admitted {
        return true;
    }
    let Some(stored) = row else {
        return false;
    };
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant admitted, row == Some(stored), index <= stored.fields.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] admitted_field_stored(stored.fields@[i]),
        decreases stored.fields.len() - index
    ))]
    while index < stored.fields.len() {
        let field = stored.fields[index];
        if field.name != "record" && field.stored != Some(true) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!admitted_field_stored(stored.fields@[index as int]));
            }
            return false;
        }
        index += 1;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant admitted, row == Some(stored), index <= stored.reset_present.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] reset_field_gone(stored.reset_present@, i),
        decreases stored.reset_present.len() - index
    ))]
    while index < stored.reset_present.len() {
        if stored.reset_present[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!reset_field_gone(stored.reset_present@, index as int));
            }
            return false;
        }
        index += 1;
    }
    true
}
