use cma_conversation_service::effect_intent_identity::*;

#[test]
fn provider_evidence_requires_the_original_boot_and_grant() {
    let authority = EffectAuthority { owner: "owner", actor: "actor", target: "sandbox", capability: 2 };
    let receiver = EffectReceiver { kind: 1, instance: "instance", incarnation: "incarnation", boot: "boot-1" };
    let execution = EffectExecution { command: "cmd", fingerprint: "command hash", dispatch: 17, prompt: "prompt", turn: "turn", agent: "agent", receiver, attempt: 7 };
    let expected = EffectIntent { id: "effect", execution, registration: "registration", grant: EffectGrant::Owner(authority), operation: 2, request: "request", provider_idempotency: Some("provider") };
    assert!(same_effect_intent(expected, expected));
    let other_boot = EffectReceiver { boot: "boot-2", ..receiver };
    assert!(!same_effect_intent(expected, EffectIntent { execution: EffectExecution { receiver: other_boot, ..execution }, ..expected }));
    assert!(!same_effect_intent(expected, EffectIntent { grant: EffectGrant::Operator(authority), ..expected }));
    assert!(!same_effect_intent(expected, EffectIntent { provider_idempotency: None, ..expected }));
    assert!(!same_effect_intent(expected, EffectIntent { operation: 1, ..expected }));
}
