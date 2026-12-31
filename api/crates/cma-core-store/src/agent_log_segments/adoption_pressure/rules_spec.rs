verus! {
    pub open spec fn adoption_entry_trigger(
        retained: u64, pending: u64, trigger: u64, stage: bool,
    ) -> bool {
        stage <==> retained as int + pending as int >= trigger
    }

    pub open spec fn measured_history_rule(
        measured: MeasuredHistory, revision: u64, head: u64, current: bool,
    ) -> bool {
        current == (measured == MeasuredHistory { revision, head, entries: head })
    }

    pub open spec fn measured_bytes_rule(total: usize, added: usize, trigger: usize, result: Option<usize>) -> bool {
        &&& (result is Some) == (total + added < trigger)
        &&& (result is Some ==> result->0 == total + added)
    }
}
