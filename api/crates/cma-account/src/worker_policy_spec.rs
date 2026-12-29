verus! {

pub open spec fn worker_commit_rule<E>(outcome: Result<(), (E, bool, bool)>, result: WorkerCommit<E>) -> bool {
    match result {
        WorkerCommit::Confirmed => outcome.is_ok(),
        WorkerCommit::Lost => outcome.is_err() && outcome->Err_0.1,
        WorkerCommit::ReadBack => outcome.is_err() && !outcome->Err_0.1 && outcome->Err_0.2,
        WorkerCommit::Refused(error) => outcome == Err((error, false, false)),
    }
}

pub open spec fn worker_publication_rule<I>(id: I, committed: bool, completed: bool, result: WorkerPublication<I>) -> bool {
    &&& (!committed ==> result == WorkerPublication::Lost(id))
    &&& (committed && !completed ==> result == WorkerPublication::Acknowledge(id))
    &&& (committed && completed ==> result == WorkerPublication::PublishCompletionThenAcknowledge(id))
}

pub open spec fn final_scan_rule<C>(clean: bool, checkpoint: Option<C>, result: FinalScan<C>) -> bool {
    match result {
        FinalScan::Complete(evidence) => clean && checkpoint == Some(evidence),
        FinalScan::BlockOnResidue => !clean && checkpoint.is_none(),
        FinalScan::Invalid => clean != checkpoint.is_some(),
    }
}

}
