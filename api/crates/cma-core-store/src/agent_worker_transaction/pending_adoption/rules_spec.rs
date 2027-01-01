use crate::agent_worker_transaction::adoption_witness::rules::{pending_step_rule, startup_step_rule};

verus! {

pub open spec fn pending_adoption_name_rule(stored: Option<&str>, given: Option<&str>, result: bool) -> bool {
    result <==> match (stored, given) {
        (Some(stored), Some(given)) => stored@ == given@,
        (None, None) => true,
        _ => false,
    }
}

pub open spec fn adoption_lease_rule(
    lease: Option<WorkerLease>, publisher: &Publisher, now: Option<u64>, result: bool,
) -> bool {
    result <==> {
        &&& lease matches Some(held)
        &&& now matches Some(seconds)
        &&& held.owner@ == publisher.holder@
        &&& held.fence == publisher.fence
        &&& seconds * 1_000 < held.until_ms
        &&& seconds * 1_000 < held.deadline_ms
    }
}

pub open spec fn adoption_connection_rule(
    lease: Option<WorkerLease>, publisher: &Publisher, change: &Change, result: bool,
) -> bool {
    result <==> {
        &&& change.status.0 is Restarting && change.status.1 is Ready
        &&& lease matches Some(held)
        &&& held.kind is RestartAgent && held.phase is Executing
        &&& held.fence == publisher.fence && held.owner@ == publisher.holder@
        &&& !change.next_leased
        &&& change.conversation.0 is Some
        &&& pending_adoption_name_rule(change.conversation.0, change.conversation.1, true)
        &&& change.events is Nothing
        &&& change.last_seq.0 == change.last_seq.1
        &&& !change.worktree_changed
        &&& !change.sandbox_event
    }
}

pub open spec fn adoption_publication_rule(
    lease: Option<WorkerLease>, publisher: &Publisher, change: &Change, result: bool,
) -> bool {
    result <==> {
        ||| change.events matches PublishedEvents::Opened(from, to) && from is Starting && to is Ready
        ||| adoption_connection_rule(lease, publisher, change, true)
    }
}

pub open spec fn adoption_source_rule(
    step: &StepFacts, revision: (u64, u64), lease: Option<WorkerLease>, publisher: &Publisher,
    now: Option<u64>, change: &Change, result: bool,
) -> bool {
    result <==> {
        &&& pending_step_rule(step, true)
        &&& revision.0 == revision.1
        &&& adoption_lease_rule(lease, publisher, now, true)
        &&& pending_adoption_name_rule(change.conversation.0, change.conversation.1, true)
        &&& change.generation.0 == change.generation.1
        &&& change.same_receipts
        &&& {
            ||| startup_step_rule(step, true) && change.events is Opened
            ||| adoption_connection_rule(lease, publisher, change, true)
        }
    }
}

pub open spec fn adoption_worktree_rule<W>(startup: bool, stored: W, published: Option<W>, result: W) -> bool {
    result == if startup && published is Some { published->0 } else { stored }
}

pub open spec fn adoption_disposition_rule(disposition: ReportedDisposition, result: bool) -> bool {
    result <==> disposition is ContinueOriginalWork
}

pub open spec fn adoption_replacement_rule<L>(witness: Option<(ReplacementFence, L)>, result: Replacement<L>) -> bool {
    match witness {
        None => result == Replacement::<L>::Answer(true),
        Some(found) => match found.0 {
            ReplacementFence::Allow => result == Replacement::<L>::Answer(true),
            ReplacementFence::Refuse => result == Replacement::<L>::Answer(false),
            ReplacementFence::Unreadable => result == Replacement::<L>::Answer(false),
            ReplacementFence::CheckLineage => result == Replacement::Compare(found.1),
        },
    }
}

pub open spec fn adoption_rows_rule<A, B>(workspace: Option<A>, worktree: Option<B>, result: Option<(A, B)>) -> bool {
    match result {
        Some(rows) => workspace == Some(rows.0) && worktree == Some(rows.1),
        None => workspace is None || worktree is None,
    }
}

pub open spec fn adoption_events_rule(names: Seq<EventName>, events: PublishedEvents) -> bool {
    match events {
        PublishedEvents::Nothing => names.len() == 0,
        PublishedEvents::Opened(from, to) => names =~= seq![EventName::ConversationOpened, EventName::StatusChanged(from, to)],
        PublishedEvents::Other => names.len() > 0 && !(names.len() == 2 && names[0] is ConversationOpened && names[1] is StatusChanged),
    }
}

}
