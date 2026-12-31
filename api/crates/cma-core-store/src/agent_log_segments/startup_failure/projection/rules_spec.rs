verus! {

pub open spec fn startup_worktree_rule(status: WorktreeStatus, may_fail: bool) -> bool {
    may_fail == (status is Creating)
}

#[verifier::prophetic]
pub open spec fn startup_message_binding_rule<B, F: FnOnce(&B, &B) -> bool>(
    held: Option<&B>, claimed: Option<&B>, same: F, kept: bool,
) -> bool {
    match (held, claimed) {
        (Some(held), Some(claimed)) => same.ensures((held, claimed), kept),
        (held, claimed) => kept == (held is None && claimed is None),
    }
}

pub open spec fn startup_write_rule(segmented: bool, rows: usize, write: StartingWrite) -> bool {
    write == if segmented {
        StartingWrite::Segments
    } else if rows == 0 {
        StartingWrite::Revision
    } else {
        StartingWrite::Rows
    }
}

pub open spec fn hexadecimal(byte: u8) -> bool {
    0x30 <= byte <= 0x39 || 0x41 <= byte <= 0x46 || 0x61 <= byte <= 0x66
}

pub open spec fn startup_digest_rule(stored: StoredDigest<'_>, recorded: bool) -> bool {
    recorded == match stored {
        StoredDigest::Null => true,
        StoredDigest::Text(digest) => digest@.len() == 64 && forall|i: int| 0 <= i < 64 ==> hexadecimal(#[trigger] digest@[i]),
        StoredDigest::Absent | StoredDigest::Other => false,
    }
}

#[verifier::prophetic]
pub open spec fn startup_ended_rule<D, F: FnOnce(&D, &D) -> bool>(
    recorded: &D, reservation: &D, remains: StartupRemains, same: F, ended: bool,
) -> bool {
    let removed = {
        &&& !remains.open_request && !remains.open_receiver
        &&& !remains.skills && !remains.skill_refusal && !remains.checkout_refusal
    };
    if ended {
        removed && same.ensures((recorded, reservation), true)
    } else {
        !removed || same.ensures((recorded, reservation), false)
    }
}

#[verifier::prophetic]
pub open spec fn startup_skills_rule<S, F: FnOnce(&S, &S) -> bool>(
    claimed: Option<&S>, recorded: &S, same: F, fit: bool,
) -> bool {
    match claimed {
        None => fit,
        Some(claimed) => same.ensures((claimed, recorded), fit),
    }
}

#[verifier::prophetic]
pub open spec fn startup_written_rule<T, F: FnOnce(&T, &T) -> bool>(
    stored: Option<&T>, expected: &T, same: F, written: bool,
) -> bool {
    match stored {
        Some(stored) => same.ensures((stored, expected), written),
        None => !written,
    }
}

#[verifier::prophetic]
pub open spec fn startup_end_receipt_rule<D, B, F: FnOnce(&D, &D) -> bool, G: FnOnce(&B, &B) -> bool>(
    receipt: (&D, &D), operation: (Option<&B>, Option<&B>), same_receipt: F, same_operation: G, fits: bool,
) -> bool {
    match operation {
        (Some(stored), Some(named)) => if fits {
            same_receipt.ensures(receipt, true) && same_operation.ensures((stored, named), true)
        } else {
            same_receipt.ensures(receipt, false) || same_operation.ensures((stored, named), false)
        },
        _ => !fits,
    }
}

} // verus!
