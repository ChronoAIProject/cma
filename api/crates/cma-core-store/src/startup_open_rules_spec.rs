verus! {

pub open spec fn startup_open_pin_result(
    pinned: Option<StartupProvenance<'_>>, current: StartupProvenance<'_>, result: StartupOpenPin,
) -> bool {
    match pinned {
        None => result is Absent,
        Some(pin) => {
            let same_workspace = match (pin.workspace, current.workspace) {
                (Some(before), Some(after)) => before@ == after@,
                _ => pin.workspace.is_some() && current.workspace.is_some(),
            };
            let same_operation = pin.sandbox@ == current.sandbox@ && same_workspace
                && pin.origin > 0 && pin.origin == current.origin
                && pin.home@.len() > 0 && pin.home@ == current.home@;
            let same_generation = pin.generation > 0 && pin.generation == current.generation;
            let same_receiver = same_operation && pin.boot@ == current.boot@;
            let valid_predecessor = same_operation && pin.boot@.len() > 0;
            &&& (result is Current <==> same_generation && same_receiver)
            &&& (result is Conflict <==> same_generation && !same_receiver)
            &&& (result is Closed <==> 0 < pin.generation < current.generation && valid_predecessor)
            &&& (result is Corrupt <==> pin.generation == 0 || pin.generation > current.generation
                || (pin.generation < current.generation && !valid_predecessor))
            &&& !(result is Absent)
        }
    }
}

pub open spec fn startup_skill_failure_result(failure: StartupSkillDisposition, result: (&str, &str)) -> bool {
    match failure {
        StartupSkillDisposition::Invalid => (result.0@, result.1@)
            == ("agent_skill_invalid"@, "Resolved Agent skill material is invalid"@),
        StartupSkillDisposition::Missing => (result.0@, result.1@)
            == ("agent_skill_material_missing"@, "The retained Agent home has no pinned skill material"@),
        StartupSkillDisposition::NotFound => (result.0@, result.1@)
            == ("agent_skill_not_found"@, "An Agent profile skill is unavailable"@),
    }
}

pub open spec fn startup_command_origin_result(operation: &str, recorded: u64, current: u64, result: bool) -> bool {
    result == (operation@.len() > 0 && 1 <= recorded < current)
}

pub open spec fn startup_hex_digit(value: u8) -> bool {
    48 <= value <= 57 || 65 <= value <= 70 || 97 <= value <= 102
}

pub open spec fn startup_checkout_refusal_result(expected: Option<&str>, effect: &str, request_digest: &[u8], detail: &str, result: bool) -> bool {
    let receipt_names_the_operation = expected matches Some(key) && key@ == effect@;
    let well_formed = request_digest@.len() == 64 && (forall |i: int| 0 <= i < 64 ==> startup_hex_digit(#[trigger] request_digest@[i]));
    result == (receipt_names_the_operation && well_formed && detail@.len() > 0)
}

pub open spec fn startup_checkout_failure_result(detail: &str, result: (&str, &str, &str)) -> bool {
    (result.0@, result.1@, result.2@) == ("agent_runtime_rejected"@, "agent_worktree_checkout_retained: "@, detail@)
}

#[verifier::prophetic]
pub open spec fn startup_record_skill_result<'a, T, F: Fn(&'a T) -> bool>(
    stored: Option<&'a T>, is_null: F, result: Option<&'a T>,
) -> bool {
    match stored {
        None => result.is_none(),
        Some(value) => (is_null.ensures((value,), true) && result.is_none())
            || (is_null.ensures((value,), false) && result == Some(value)),
    }
}

pub open spec fn startup_lower_hex(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn startup_runtime_provenance_result(
    generation: Option<u64>, boot: &[u8], result: Option<u64>,
) -> bool {
    let complete = (generation matches Some(g) && g > 0)
        && boot@.len() == 32
        && (forall |i: int| 0 <= i < 32 ==> startup_lower_hex(#[trigger] boot@[i]));
    match result {
        None => !complete,
        Some(retained_generation) => complete && generation == Some(retained_generation),
    }
}

pub open spec fn startup_attachment_result(
    runtime: Option<&str>, generation: u64, boot: &str, effect: &str,
    authority: u64, conversation: &str, conversation_generation: u64,
    result: Result<StartupAttachmentFields<'_>, StartupAttachmentError>,
) -> bool {
    let values = seq![generation, authority, conversation_generation];
    let fits = forall |i: int| 0 <= i < values.len() ==> #[trigger] values[i] <= i64::MAX as int;
    match result {
        Ok(fields) => {
            &&& runtime matches Some(id) && id@ == fields.runtime_id@
            &&& fits
            &&& (fields.generation as int, fields.authority_fence as int, fields.conversation_generation as int)
                == (generation as int, authority as int, conversation_generation as int)
            &&& (fields.boot_id@, fields.effect_key@, fields.conversation_id@)
                == (boot@, effect@, conversation@)
        },
        Err(StartupAttachmentError::MissingRuntime) => runtime.is_none(),
        Err(StartupAttachmentError::Unsigned(value)) => runtime.is_some()
            && value > i64::MAX as int
            && (
                value == generation
                || (generation <= i64::MAX as int && value == authority)
                || (generation <= i64::MAX as int && authority <= i64::MAX as int && value == conversation_generation)
            ),
    }
}

pub open spec fn startup_open_target_result(
    expected: StartupOpenTarget<'_>, payload: StartupOpenTarget<'_>, result: bool,
) -> bool {
    result == ((expected.effect@, expected.agent@, expected.workspace@, expected.worktree@)
        == (payload.effect@, payload.agent@, payload.workspace@, payload.worktree@)
        && (match (expected.base, payload.base) {
            (Some(base), Some(actual)) => base@ == actual@,
            _ => false,
        }))
}

pub open spec fn startup_skill_material_result<T>(
    pinned: Option<&[T]>, supplied: Option<&[T]>, retained: Option<&[T]>, result: Option<&[T]>,
) -> bool {
    let candidates = seq![pinned, supplied, retained];
    match result {
        None => forall |i: int| 0 <= i < candidates.len() ==> (#[trigger] candidates[i]).is_none(),
        Some(material) => exists |i: int| 0 <= i < candidates.len()
            && #[trigger] candidates[i] == Some(material)
            && (forall |j: int| 0 <= j < i ==> (#[trigger] candidates[j]).is_none()),
    }
}

#[verifier::prophetic]
pub open spec fn startup_skill_agreement_result<'a, T, F: Fn(&'a [T], &'a [T]) -> bool>(
    supplied: Option<&'a [T]>, retained: Option<&'a [T]>, material: &'a [T], equal: F, result: bool,
) -> bool {
    let agrees = |candidate: Option<&'a [T]>, same: bool| match candidate {
        Some(candidate) => equal.ensures((candidate, material), same),
        None => same,
    };
    (agrees(supplied, false) && !result)
        || (agrees(supplied, true) && agrees(retained, result))
}

pub open spec fn startup_skill_archive_result(
    selected: StartupSkillArchive<'_>, runtime: StartupSkillArchive<'_>, result: bool,
) -> bool {
    result == ((selected.id@, selected.archive_sha256@) == (runtime.id@, runtime.archive_sha256@)
        && (match (selected.version, runtime.version) {
            (Some(version), Some(actual)) => version@ == actual@,
            _ => false,
        }))
}

pub open spec fn startup_skill_count_result(selected: usize, runtime: usize, result: bool) -> bool {
    result <==> selected == runtime
}

pub open spec fn startup_legacy_skill_count_result(
    references: usize, runtime: usize, result: usize,
) -> bool {
    result <= references && result <= runtime && (result == references || result == runtime)
}

pub open spec fn startup_checkout_lease_result(start: bool, fencing: bool, result: bool) -> bool {
    result <==> start && fencing
}

pub open spec fn startup_legacy_skill_fields_result<S: Copy, I>(
    source: S, id: &I, version: Option<&str>, archive: &str, result: Option<StartupLegacySkillFields<'_, S, I>>,
) -> bool {
    match (version, result) {
        (None, None) => true,
        (Some(version), Some(fields)) => fields.source == source
            && (fields.id, fields.name, fields.version@, fields.archive_sha256@)
                == (id, None, version@, archive@),
        _ => false,
    }
}

#[verifier::prophetic]
pub open spec fn startup_retained_bson_result<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    observed: Option<&'a T>, expected: &'a T, equal: F, result: bool,
) -> bool {
    match observed {
        None => !result,
        Some(observed) => equal.ensures((observed, expected), result),
    }
}

pub open spec fn startup_skill_archives_result(
    selected: Seq<StartupSkillArchive<'_>>, runtime: Seq<StartupSkillArchive<'_>>, result: bool,
) -> bool {
    result <==> (selected.len() == runtime.len()
        && forall |i: int| 0 <= i < selected.len() ==> startup_skill_archive_result(#[trigger] selected[i], runtime[i], true))
}

#[verifier::prophetic]
pub open spec fn startup_skill_pin_result<'a, T, E, F, S, A>(
    supplied: Option<&'a [T]>, retained: Option<&'a [T]>, material: &'a [T], equal: F,
    selection: S, archives: A, result: bool,
) -> bool
where F: Fn(&'a [T], &'a [T]) -> bool, S: FnOnce() -> Result<(), E>, A: FnOnce() -> bool
{
    exists |agrees: bool| #[trigger] startup_skill_agreement_result(supplied, retained, material, equal, agrees)
        && if agrees {
            exists |checked: Result<(), E>| #[trigger] selection.ensures((), checked)
                && if checked is Ok { archives.ensures((), result) } else { !result }
        } else {
            !result
        }
}

#[verifier::prophetic]
pub open spec fn startup_pin_replay_result<V, E, R, S, T, C>(
    provenance: bool, skills: S, target: T, selection: C, result: Result<bool, E>,
) -> bool
where S: FnOnce() -> Result<bool, E>, T: FnOnce() -> bool, C: FnOnce() -> Result<V, R>
{
    if !provenance {
        result == Ok::<bool, E>(false)
    } else {
        exists |pinned: Result<bool, E>| #[trigger] skills.ensures((), pinned) && match pinned {
            Err(error) => result == Err::<bool, E>(error),
            Ok(false) => result == Ok::<bool, E>(false),
            Ok(true) => exists |aimed: bool| #[trigger] target.ensures((), aimed) && if aimed {
                exists |chosen: Result<V, R>| #[trigger] selection.ensures((), chosen)
                    && result == Ok::<bool, E>(chosen is Ok)
            } else {
                result == Ok::<bool, E>(false)
            },
        }
    }
}

// A present list can be compared with the material, with one answer.
#[verifier::prophetic]
pub open spec fn single_material_answer<'a, T, F: Fn(&'a [T], &'a [T]) -> bool>(equal: F, candidate: Option<&'a [T]>, material: &'a [T]) -> bool {
    match candidate {
        Some(candidate) => equal.requires((candidate, material))
            && !(equal.ensures((candidate, material), true) && equal.ensures((candidate, material), false)),
        None => true,
    }
}

// A list does not stand against the material: it is absent or equal.
#[verifier::prophetic]
pub open spec fn startup_material_open<'a, T, F: Fn(&'a [T], &'a [T]) -> bool>(equal: F, candidate: Option<&'a [T]>, material: &'a [T]) -> bool {
    match candidate {
        Some(candidate) => equal.ensures((candidate, material), true),
        None => true,
    }
}

// Every question is asked only after the one before it allowed the pin. Each has one complete answer.
#[verifier::prophetic]
pub open spec fn startup_skill_pin_answers<'a, T, E, F, S, A>(
    supplied: Option<&'a [T]>, retained: Option<&'a [T]>, material: &'a [T], equal: F, selection: S, archives: A,
) -> bool
where F: Fn(&'a [T], &'a [T]) -> bool, S: FnOnce() -> Result<(), E>, A: FnOnce() -> bool
{
    startup_material_answers(supplied, retained, material, equal)
        && (startup_material_open(equal, supplied, material)
            ==> (startup_material_open(equal, retained, material) ==> selection.requires(())
                && (forall |a: Result<(), E>, b: Result<(), E>| #[trigger] selection.ensures((), a) && #[trigger] selection.ensures((), b) ==> a == b)
                && (forall |checked: Result<(), E>| #[trigger] selection.ensures((), checked) && checked is Ok ==> archives.requires(())
                    && !(archives.ensures((), true) && archives.ensures((), false)))))
}

// The target is read only behind a kept skill pin, the selection only behind the target. Each has one complete answer.
#[verifier::prophetic]
pub open spec fn startup_pin_replay_answers<V, E, R, S, T, C>(skills: S, target: T, selection: C) -> bool
where S: FnOnce() -> Result<bool, E>, T: FnOnce() -> bool, C: FnOnce() -> Result<V, R>
{
    skills.requires(())
        && (forall |a: Result<bool, E>, b: Result<bool, E>| #[trigger] skills.ensures((), a) && #[trigger] skills.ensures((), b) ==> a == b)
        && (skills.ensures((), Ok::<bool, E>(true)) ==> target.requires(()) && !(target.ensures((), true) && target.ensures((), false))
            && (target.ensures((), true) ==> selection.requires(())
                && (forall |a: Result<V, R>, b: Result<V, R>| #[trigger] selection.ensures((), a) && #[trigger] selection.ensures((), b) ==> a == b)))
}

// The retained list is compared only after the supplied one stands.
#[verifier::prophetic]
pub open spec fn startup_material_answers<'a, T, F: Fn(&'a [T], &'a [T]) -> bool>(
    supplied: Option<&'a [T]>, retained: Option<&'a [T]>, material: &'a [T], equal: F,
) -> bool {
    single_material_answer(equal, supplied, material)
        && (startup_material_open(equal, supplied, material) ==> single_material_answer(equal, retained, material))
}

// A stored value can be tested for null, with one answer.
#[verifier::prophetic]
pub open spec fn startup_record_answers<'a, T, F: Fn(&'a T) -> bool>(stored: Option<&'a T>, is_null: F) -> bool {
    match stored {
        Some(value) => is_null.requires((value,)) && single_null_answer(is_null, value),
        None => true,
    }
}

// A value is null or it is not.
#[verifier::prophetic]
pub open spec fn single_null_answer<'a, T, F: Fn(&'a T) -> bool>(is_null: F, value: &'a T) -> bool {
    !(is_null.ensures((value,), true) && is_null.ensures((value,), false))
}

// An observed value can be compared with the expected one, with one answer.
#[verifier::prophetic]
pub open spec fn startup_bson_answers<'a, T, F: Fn(&'a T, &'a T) -> bool>(observed: Option<&'a T>, expected: &'a T, equal: F) -> bool {
    match observed {
        Some(observed) => equal.requires((observed, expected)) && single_bson_answer(equal, observed, expected),
        None => true,
    }
}

// Two values are equal or they are not.
#[verifier::prophetic]
pub open spec fn single_bson_answer<'a, T, F: Fn(&'a T, &'a T) -> bool>(equal: F, observed: &'a T, expected: &'a T) -> bool {
    !(equal.ensures((observed, expected), true) && equal.ensures((observed, expected), false))
}

}
