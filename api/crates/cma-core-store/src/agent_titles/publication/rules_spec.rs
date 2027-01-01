verus! {

pub open spec fn title_publication_step_rule(revision: u64, last_seq: u64, step: TitlePublicationStep) -> bool {
    match step {
        TitlePublicationStep::Next { revision: next, sequence } => {
            next as int == revision as int + 1 && sequence as int == last_seq as int + 1
        },
        TitlePublicationStep::NoRevision => revision == u64::MAX,
        TitlePublicationStep::NoSequence => revision < u64::MAX && last_seq == u64::MAX,
    }
}

pub open spec fn title_guard_generation_rule(stored: StoredGeneration, guard: GuardGeneration) -> bool {
    match guard {
        GuardGeneration::Bound(generation) => match stored {
            StoredGeneration::Int64(value) => 0 < value && generation as int == value as int,
            _ => false,
        },
        GuardGeneration::Absent => stored is Null,
        GuardGeneration::Corrupt => match stored {
            StoredGeneration::Int64(value) => value <= 0,
            StoredGeneration::Null => false,
            StoredGeneration::Malformed => true,
        },
    }
}

}
