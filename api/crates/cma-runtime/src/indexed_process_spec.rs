use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn held_generation_rule(current: u64, scope: u64, result: Option<u64>) -> bool {
    &&& (result is None <==> scope > current)
    &&& (result is Some ==> (scope == 0 ==> result->Some_0 == current)
        && (scope != 0 ==> result->Some_0 == scope))
}

pub open spec fn held_key_view(key: HeldKey<'_>) -> (Option<Seq<char>>,Option<u64>) {
    match key {
        HeldKey::Resource(id) => (Some(id@),None),
        HeldKey::Generation(generation) => (None,Some(generation)),
    }
}

pub open spec fn held_key_rule(recorded: HeldKey<'_>, requested: HeldKey<'_>, result: bool) -> bool {
    result <==> held_key_view(recorded) == held_key_view(requested)
}

pub open spec fn authority_anchor_rule(present: Option<u64>, first: Option<u64>, last: Option<u64>, result: Option<(usize, u64)>) -> bool {
    let fences = seq![present, first, last];
    &&& (result is None <==> present is None && first is None && last is None)
    &&& (result is Some ==> result->Some_0.0 < 3
        && fences[result->Some_0.0 as int] is Some
        && (forall|i: int| 0 <= i < result->Some_0.0 ==> #[trigger] fences[i] is None)
        && (forall|i: int| 0 <= i < 3 && #[trigger] fences[i] is Some ==> fences[i]->Some_0 <= result->Some_0.1)
        && (exists|i: int| 0 <= i < 3 && #[trigger] fences[i] == Some(result->Some_0.1)))
}

pub open spec fn same_payload_rule(actual: Option<&[u8]>, source: Option<&[u8]>, result: bool) -> bool {
    result <==> match (actual, source) {
        (Some(a), Some(b)) => crate::enforcement::same_bytes(a@, b@),
        (None, None) => true,
        _ => false,
    }
}

pub open spec fn stored_columns_rule(actual: [Option<&[u8]>; 3], source: [Option<&[u8]>; 3], result: bool) -> bool {
    result <==> (forall|i: int| 0 <= i < 3 ==> same_payload_rule(#[trigger] actual@[i], source@[i], true))
}

pub open spec fn retire_pending_rule(status: JournalStatus, result: bool) -> bool {
    !result <==> status is Started
}

pub open spec fn affected_process_rule(subject: MutationSubject<'_>, status: JournalStatus, result: Option<&str>) -> bool {
    match subject {
        MutationSubject::OpenAgent { agent, .. } => result is Some && result->Some_0@ == agent@,
        MutationSubject::CloseAgent { agent } => (result is Some <==> status is Completed)
            && (result is Some ==> result->Some_0@ == agent@),
        _ => result is None,
    }
}

pub open spec fn opening_owner_rule(subject: MutationSubject<'_>, requested: &str, result: bool) -> bool {
    result <==> match subject {
        MutationSubject::OpenAgent { agent, .. } => agent@ == requested@,
        _ => false,
    }
}

pub open spec fn refresh_process_rule(inserted: usize, result: bool) -> bool {
    !result <==> inserted > 0
}

pub open spec fn process_counter_rule(change: i64, result: CounterAction) -> bool {
    &&& (result is Debit <==> change < 0)
    &&& (result is Keep <==> change == 0)
    &&& (change > 0 ==> result == CounterAction::Credit(change))
}

pub open spec fn retained_open_rule(status: JournalStatus, closed: bool, operation: &str, projected: Option<&str>, result: Option<bool>) -> bool {
    let obsolete = status is Failed || closed;
    let same = projected is Some && projected->Some_0@ == operation@;
    &&& (result == Some(false) <==> obsolete)
    &&& (result == Some(true) <==> !obsolete && same)
    &&& (result is None <==> !obsolete && !same)
}

pub open spec fn integrity_reply_rule(reply: &str, result: bool) -> bool {
    result <==> reply@ == "ok"@
}

pub open spec fn process_count_rule(count: u64, result: Option<i64>) -> bool {
    &&& (result is Some <==> count < 9223372036854775808)
    &&& (result is Some ==> result->Some_0 as int == count as int)
}

pub open spec fn process_coordinates_rule(actual: Option<(&str, &str)>, projected: Option<(&str, &str)>, result: bool) -> bool {
    result <==> ((actual is None <==> projected is None)
        && (actual is Some ==> (actual->Some_0.0@, actual->Some_0.1@)
            == (projected->Some_0.0@, projected->Some_0.1@)))
}

pub open spec fn sealed_generation_rule(admission: &str, stored: &[u8], expected: u64, result: bool) -> bool {
    result <==> (admission@ == "import_held"@ && crate::enforcement::fence_decoding_rule(stored@, Some(expected)))
}

}
