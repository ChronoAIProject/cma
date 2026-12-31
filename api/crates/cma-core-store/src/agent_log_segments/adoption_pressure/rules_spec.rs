verus! {
    pub open spec fn adoption_entry_trigger(
        retained: u64, pending: u64, trigger: u64, stage: bool,
    ) -> bool {
        stage <==> retained as int + pending as int >= trigger
    }
}
