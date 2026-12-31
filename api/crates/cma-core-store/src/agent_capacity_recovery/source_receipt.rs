//! Retained recovery publication source checks for a captured segment head.

use crate::{
    agent_log_segments::{
        publication::Publication,
        writer_reconcile::rules::{
            receipt_predecessor_matches, ReceiptHead, ReceiptPosition, SealPosition,
        },
        Head, Seal,
    },
    agent_log_storage::publication_admission::fingerprint,
};

pub mod rules;

// formal: blocked — Borrow the original receipt coordinates and predecessor bytes. | Rust String and Option borrows | The text and the optional bytes are borrowed and the numbers are copied unchanged. | capacity_source_receipt::captured_head_uses_the_receipt_predecessor
fn retained(receipt: &Publication) -> ReceiptPosition<'_> {
    ReceiptPosition {
        incarnation: &receipt.incarnation,
        revision: receipt.head_revision,
        last: receipt.last_seq,
        ordinal: receipt.active_ordinal,
        predecessor: receipt.previous_seal.as_ref().map(fingerprint),
    }
}

// formal: core — Select the original seal lookup from the captured source. | BSON | Borrow head and receipt positions and the optional binary witnesses. | agent_capacity_recovery::source_receipt::rules::recovery_source_head
pub fn source_head(receipt: &Publication, head: &Head) -> ReceiptHead {
    let observed = ReceiptPosition {
        incarnation: &head.incarnation,
        revision: head.revision,
        last: head.last_seq,
        ordinal: head.active_ordinal,
        predecessor: head.previous_seal.as_ref().map(fingerprint),
    };
    rules::recovery_source_head(&retained(receipt), &observed)
}

// formal: core — Check the original seal against the exact addressed source. | BSON | Borrow the observed digest and the original predecessor fields. | agent_log_segments::writer_reconcile::rules::receipt_predecessor_matches
pub fn source_predecessor(receipt: &Publication, head: &Head, ordinal: i64, seal: &Seal) -> bool {
    receipt_predecessor_matches(
        &head.agent_id,
        &head.incarnation,
        ordinal,
        receipt.expected_seq,
        &retained(receipt).predecessor,
        &SealPosition {
            agent: &seal.agent_id,
            incarnation: &seal.incarnation,
            ordinal: seal.ordinal,
            end: seal.end_seq,
            digest: fingerprint(&seal.seal_digest),
        },
    )
}
