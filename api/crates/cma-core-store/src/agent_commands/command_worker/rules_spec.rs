verus! {
    pub open spec fn worker_session_rule(kind: ChangeKind, has_member: bool, opening: WorkerSession) -> bool {
        opening == if has_member && kind != ChangeKind::Reconcile && kind != ChangeKind::Reject {
            WorkerSession::WithoutPermit
        } else {
            WorkerSession::Admitted
        }
    }

    pub open spec fn worker_attempt_rule(end: WorkerEnd, next: NextWorkerStep) -> bool {
        next == match end {
            WorkerEnd::Refused { conflict, reconciling } => if conflict && reconciling { NextWorkerStep::AfterYield } else { NextWorkerStep::Refuse },
            WorkerEnd::Driver { transient } => if transient { NextWorkerStep::AfterYield } else { NextWorkerStep::Unavailable },
            WorkerEnd::CommitAborted => NextWorkerStep::AtOnce,
            WorkerEnd::CommitFailed => NextWorkerStep::Unavailable,
            WorkerEnd::CommitUnknown { stored } => if stored { NextWorkerStep::Answer } else { NextWorkerStep::Unavailable },
        }
    }

    pub open spec fn readback_source_rule(has_command: bool, blocked: bool, source: ReadbackSource) -> bool {
        source == if has_command && blocked { ReadbackSource::Block } else { ReadbackSource::Receipt }
    }

    pub open spec fn full_scan_rule(examined: u16, limit: u16, full: bool) -> bool {
        full <==> examined == limit
    }

    pub open spec fn scanned_row_rule(read: RowRead, valid_receipt: Option<bool>, row: ScannedRow) -> bool {
        row == match read {
            RowRead::Command => if valid_receipt == Some(false) { ScannedRow::Record } else { ScannedRow::Return },
            RowRead::Damaged => ScannedRow::Record,
            RowRead::Refused => ScannedRow::Refuse,
        }
    }

    pub open spec fn observed_lifetime_rule(
        joined: usize, lease: Option<JoinedLease<'_>>, agent: &str, now: i64, lifetime: Option<u64>,
    ) -> bool {
        lifetime == if joined == 1 && lease is Some && lease->0.agent@ == agent@
            && 0 < lease->0.expires_at - now <= i64::MAX {
            Some((lease->0.expires_at - now) as u64)
        } else {
            None
        }
    }
}
