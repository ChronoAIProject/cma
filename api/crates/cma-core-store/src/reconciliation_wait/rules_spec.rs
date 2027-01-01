verus! {
    pub open spec fn reconciliation_answer_rule<T, E>(end: ReconciliationEnd<T, E>, answer: ReconciliationAnswer<T, E>) -> bool {
        match end {
            ReconciliationEnd::Finished(result) => answer == ReconciliationAnswer::<T, E>::Result(result),
            ReconciliationEnd::Stopped(error) => answer == ReconciliationAnswer::<T, E>::Lost(error),
            ReconciliationEnd::Late => answer is RunsOn,
        }
    }
}
