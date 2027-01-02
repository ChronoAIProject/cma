use crate::person_access::{RowState, StoredAccess};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// The subject CAS required to publish a sign-in and its retirement wake.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignInSubject<'a> {
    Absent,
    Unfenced,
    Current { incarnation: &'a str, revision: u64 },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Issued<'a> {
    pub error: bool,
    pub refresh: bool,
    pub token_type: &'a [u8],
    pub lifetime: u64,
    pub token: &'a [u8],
    pub scopes: &'a [&'a str],
    /// The decoder trims each service before handing over the full list.
    pub services: &'a [&'a str],
    pub limited: Option<bool>,
    pub expiry: Option<bool>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Binding<'a> {
    Inspect,
    Created(Option<Issued<'a>>),
    Returning { endpoint: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum MarkRead {
    Initial,
    Memory,
    Winner,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum MarkFence<'a> {
    Matched(u64),
    Stored(Option<&'a str>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Transaction {
    Written,
    Refused,
    Invalid,
    ConfirmedRetry,
    Uncertain,
    Committed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Return {
    Found,
    Missing,
    Attempted,
    Malformed,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Observation<'a> {
    Unsupported {
        writing: bool,
    },
    /// The outer option identifies the row, the inner one its readable owner.
    Mark {
        owner: &'a str,
        stored: Option<Option<&'a str>>,
        present: bool,
        text: Option<&'a str>,
        stage: MarkRead,
    },
    Admission {
        closed: bool,
        reuse: bool,
    },
    Prepare {
        mark: &'a str,
        handle: bool,
        expected: SignInSubject<'a>,
    },
    Fence {
        before: &'a str,
        fence: MarkFence<'a>,
        closed: Option<bool>,
        expected: SignInSubject<'a>,
    },
    Finish {
        admission: bool,
        outcome: Transaction,
    },
    Binding {
        id: &'a [u8],
        purpose: Binding<'a>,
    },
    Offer {
        stored: StoredAccess,
        owner: bool,
        leased: bool,
        valid: bool,
        revision: u64,
        generation: u64,
    },
    /// A definite refusal rules out any late write.
    Write {
        refused: bool,
        uncertain: bool,
    },
    Readback {
        offered: &'a str,
        pending: Option<SignInSubject<'a>>,
        read: Option<RowState<'a>>,
        owner: bool,
        valid: bool,
        stored: Option<&'a str>,
    },
    Winner {
        owner: bool,
        stored: Option<StoredAccess>,
        incarnation: bool,
        pair: bool,
    },
    /// Decoded stores do not acquire a database lease.
    Receipt {
        owner: bool,
        lease: Option<bool>,
    },
    /// A matched snapshot has an exact running receipt and a live lease.
    Selection {
        rows: Option<usize>,
        owner: &'a str,
        /// No document, a document without a readable owner, or its owner.
        stored: Option<Option<&'a str>>,
        id: bool,
        key: bool,
    },
    KeyRejected(&'a str),
    Return(Return),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action<'a> {
    InvalidOwner,
    InvalidMark,
    CheckStanding,
    CreateMark,
    UseMark,
    Closed,
    TakeFence,
    Write(SignInSubject<'a>),
    Commit,
    Confirmed,
    RetryTransaction,
    Refuse,
    Invalid,
    Unavailable,
    NoPair,
    CheckToken,
    CheckExpiry,
    Reconcile,
    Accept,
    Insert,
    Replace {
        revision: u64,
        generation: u64,
    },
    WakeAndRead,
    Pending,
    Keep,
    GiveBack,
    CheckAccess {
        wake: bool,
    },
    ReadDecoded,
    Read {
        status: &'static str,
        step: &'static str,
    },
    Open,
    PrepareReturn,
    Delete,
    Done,
    Warn,
}
