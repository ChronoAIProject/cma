verus! {

pub open spec fn same_subject_coordinates(left: MutationSubject<'_>, right: MutationSubject<'_>) -> bool {
    match (left, right) {
        (MutationSubject::AddWorktree { workspace: a, name: b, base: c },
            MutationSubject::AddWorktree { workspace: x, name: y, base: z }) => a@ == x@ && b@ == y@ && c@ == z@,
        (MutationSubject::RemoveWorktree { workspace: a, name: b },
            MutationSubject::RemoveWorktree { workspace: x, name: y }) => a@ == x@ && b@ == y@,
        (MutationSubject::CreateAgentHome { agent: a }, MutationSubject::CreateAgentHome { agent: b })
        | (MutationSubject::CloseAgent { agent: a }, MutationSubject::CloseAgent { agent: b })
        | (MutationSubject::RemoveAgentHome { agent: a }, MutationSubject::RemoveAgentHome { agent: b }) => a@ == b@,
        (MutationSubject::OpenAgent { agent: a, cwd: b, home: c },
            MutationSubject::OpenAgent { agent: x, cwd: y, home: z }) => a@ == x@ && b@ == y@ && c@ == z@,
        _ => false,
    }
}

pub open spec fn ordinary_mutation_subject_rule(left: MutationSubject<'_>, right: MutationSubject<'_>, equal: bool) -> bool {
    &&& (equal && left is OpenAgent ==> right is OpenAgent)
    &&& (equal && !(left is OpenAgent && !(right is OpenAgent)) ==> same_subject_coordinates(left, right))
    &&& (same_subject_coordinates(left, right) ==> equal)
}

pub open spec fn mutation_subject_operation_rule(subject: MutationSubject<'_>, operation: JournalOperation) -> bool {
    &&& (subject is OpenAgent ==> operation is AgentOpen)
    &&& (subject is CloseAgent ==> operation is AgentClose)
    &&& (!(subject is OpenAgent) && !(subject is CloseAgent) ==> operation is RuntimeMutation)
}

}
