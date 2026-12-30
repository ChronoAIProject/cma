use crate::rules::{frozen_revocation_metadata_matches, refresh_action};

verus! {

pub open spec fn next_revocation_page_result(
    after: u32, total: u32, out: Option<(u32, u32)>,
) -> bool {
    &&& (out.is_none() <==> after >= total)
    &&& (out.is_some() ==> out->Some_0.0 == after && out->Some_0.1 == 32)
}

pub open spec fn member_revocation_page_result(
    size: usize, cursor: u32, total: u32, erased: Seq<u32>, out: PageAction,
) -> bool {
    if size == 0 {
        let exhausted = forall |ordinal: u32| cursor < ordinal <= total ==> #[trigger] erased.contains(ordinal);
        out == if exhausted { PageAction::End } else { PageAction::Corrupt }
    } else {
        out == if size <= 32 { PageAction::Read } else { PageAction::Corrupt }
    }
}

pub open spec fn required_effect_page_result(size: usize, out: ExecutionResult<()>) -> bool {
    out == if 1 <= size <= 32 { Ok(()) } else { Err(ExecutionError::Corrupt) }
}

pub open spec fn exact_intent_text(before: Option<&str>, after: Option<&str>) -> bool {
    match (before, after) {
        (None, None) => true,
        (Some(before), Some(after)) => before@ == after@,
        _ => false,
    }
}

pub open spec fn equal_intent_text_prefix(
    before: Seq<Option<&str>>, after: Seq<Option<&str>>, prefix: int,
) -> bool {
    forall |index: int| 0 <= index < prefix
        ==> exact_intent_text(#[trigger] before[index], after[index])
}

pub open spec fn same_intent_texts_rule(
    before: Seq<Option<&str>>, after: Seq<Option<&str>>, out: bool,
) -> bool {
    out <==> before.len() == after.len() && equal_intent_text_prefix(before, after, before.len() as int)
}

pub open spec fn equal_intent_audience_prefix(
    before: Seq<&str>, after: Seq<&str>, prefix: int,
) -> bool {
    forall |index: int| 0 <= index < prefix ==> (#[trigger] before[index])@ == after[index]@
}

pub open spec fn same_intent_audience_rule(before: Seq<&str>, after: Seq<&str>, out: bool) -> bool {
    out <==> before.len() == after.len() && equal_intent_audience_prefix(before, after, before.len() as int)
}

pub open spec fn same_revocation_intent_rule(
    before: &RevocationIntentView, after: &RevocationIntentView, out: bool,
) -> bool {
    out <==> {
        &&& before.selector.0 == after.selector.0 && before.selector.1@ == after.selector.1@
        &&& before.owner.0 == after.owner.0 && before.owner.1@ == after.owner.1@
        &&& before.actor_kind == after.actor_kind
        &&& same_intent_texts_rule(before.actor_fields@, after.actor_fields@, true)
        &&& before.key_sha256@ == after.key_sha256@
        &&& before.change_kind == after.change_kind && before.change_mode == after.change_mode
        &&& same_intent_texts_rule(before.change_fields@, after.change_fields@, true)
        &&& before.audience_kind == after.audience_kind
        &&& exact_intent_text(before.audience_org, after.audience_org)
        &&& same_intent_audience_rule(before.audience_users@, after.audience_users@, true)
        &&& before.expected_share_revision == after.expected_share_revision
        &&& before.sandbox_id@ == after.sandbox_id@
        &&& before.sandbox_created_at@ == after.sandbox_created_at@
        &&& before.ancestry@ == after.ancestry@
        &&& before.original_policy_revision == after.original_policy_revision
        &&& before.proposed_id@ == after.proposed_id@
        &&& before.requested_at@ == after.requested_at@
        &&& before.fingerprint@ == after.fingerprint@
    }
}

pub open spec fn qualified_revocation_refresh_rule(
    before: &FrozenRevocation<RevocationIntentView>,
    after: &FrozenRevocation<RevocationIntentView>,
    before_erased: Seq<u32>,
    after_erased: Seq<u32>,
    out: RevocationRefresh,
) -> bool {
    if frozen_revocation_metadata_matches(before, after, true)
        && same_revocation_intent_rule(&before.intent, &after.intent, true)
    {
        refresh_action(before_erased, after_erased, out)
    } else {
        out == RevocationRefresh::Mismatch
    }
}

}
