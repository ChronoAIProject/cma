use cma_conversation_service::effect_intent_identity::*;
use vstd::prelude::*;

verus! {

pub fn provider_cannot_change_the_boot_or_authority_variant() {
    let authority = EffectAuthority { owner: "owner", actor: "actor", target: "ancestor", capability: 4 };
    let receiver = EffectReceiver { kind: 1, instance: "instance", incarnation: "incarnation", boot: "boot-a" };
    let execution = EffectExecution { command: "cmd", fingerprint: "command hash", dispatch: 17, prompt: "prompt", turn: "turn", agent: "agent", receiver, attempt: 2 };
    let expected = EffectIntent { id: "effect", execution, registration: "reg", grant: EffectGrant::Owner(authority), operation: 1, request: "request", provider_idempotency: Some("idempotency") };
    let wrong_boot = EffectIntent { execution: EffectExecution { receiver: EffectReceiver { boot: "boot-b", ..receiver }, ..execution }, ..expected };
    let wrong_authority = EffectIntent { grant: EffectGrant::Operator(authority), ..expected };
    let missing_provider = EffectIntent { provider_idempotency: None, ..expected };
    let exact = same_effect_intent(expected, expected);
    let stale = same_effect_intent(expected, wrong_boot);
    let foreign = same_effect_intent(expected, wrong_authority);
    let missing = same_effect_intent(expected, missing_provider);
    proof { reveal_strlit("boot-a"); reveal_strlit("boot-b"); }
    assert(exact && !stale && !foreign && !missing); // checks same_effect_intent_rule with provider_cannot_change_the_boot_or_authority_variant in effect_intent_identity::provider_evidence_requires_the_original_boot_and_grant
}

}
