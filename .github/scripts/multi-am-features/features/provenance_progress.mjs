import {randomUUID} from 'node:crypto';
import {isDeepStrictEqual as equal} from 'node:util';
import {assertOwner, check, hash, id, other, poll} from '../cma/core.mjs';
import {withRestoration} from '../failure.mjs';

function progressControl(adapter, lineage) {
  return async (action, fields = {}) => {
    try {
      return await adapter.provenanceBackfill({action, ...lineage, ...fields});
    } catch (cause) {
      if (/^provenance_progress_[a-z0-9_]{1,72}$/.test(cause?.message ?? '')) throw cause;
      throw new Error(`provenance_progress_control_${action}_failed`, {cause});
    }
  };
}

export async function provenanceKnownAbort({adapter, api, record, recordFailure}) {
  const {agentId, sandboxId, operationId} = record;
  check(id(agentId) && id(sandboxId) && id(operationId), 'provenance_progress_lineage_required');
  const owner = assertOwner(await adapter.ownerOf({agentId}), agentId);
  const ingress = other(owner.am);
  const agent = '/api/v1/agents/' + agentId;
  const read = async (am, path) => (await api.rawRequest(am, 'GET', agent + path)).body;
  const patch = (am, revision, system_prompt) => api.rawRequest(am, 'PATCH', agent + '/preferences', {
    key: randomUUID(), body: {expected_revision: revision, system_prompt}, timeout: 8000,
  });
  const control = progressControl(adapter, {agentId, sandboxId, operationId});
  const original = await read(owner.am, '/provenance');
  const baseline = await read(owner.am, '/preferences');
  check(original?.agent_id === agentId && original.creation_origin === 'manual'
    && equal(original, await read(ingress, '/provenance')), 'provenance_progress_original_public_readback_invalid');
  check(baseline?.prompt_supported === true && baseline.prompt_pending === false
    && Number.isSafeInteger(baseline.revision), 'provenance_progress_prompt_not_supported');

  const prompt = 'Provenance proof ' + randomUUID();
  let armed, disarmed, digest;
  await withRestoration(async () => {
    armed = await control('arm');
    check(armed?.armed === true && armed.configured === true, 'provenance_progress_not_armed');
    const held = await poll(() => control('sample'), value => Array.isArray(value?.claims) && value.claims.length > 0,
      {timeout: 20000, interval: 150, code: 'provenance_progress_claim_not_held'});
    const {claims} = held;
    check(claims.length <= 2 && new Set(claims.map(row => row.transaction_sha256)).size === claims.length
      && claims.every(row => /^[a-f0-9]{64}$/.test(row.transaction_sha256 ?? '')
        && /^[a-f0-9]{64}$/.test(row.operation_sha256 ?? '')), 'provenance_progress_claim_not_bound');
    const {body: updated} = await api.router.dispatch(agentId, am => {
      check(am === ingress, 'provenance_progress_owner_changed');
      return patch(am, baseline.revision, prompt);
    });
    check(updated?.system_prompt === prompt && updated.revision === baseline.revision + 1
      && updated.prompt_pending === false, 'provenance_progress_peer_write_unbound');
    check(equal((await control('sample'))?.claims, claims),
      'provenance_progress_peer_write_outside_transaction');
    check((await control('release', {claims}))?.released === true,
      'provenance_progress_claim_not_released');
    const verified = await poll(() => control('verify', {claims}), value => value?.aborted === true,
      {timeout: 12000, interval: 150, code: 'provenance_progress_abort_transaction_unproven'});
    digest = claims.find(row => row.transaction_sha256 === verified.transaction_sha256)?.operation_sha256;
    check(digest, 'provenance_progress_abort_transaction_unbound');
    const completed = await poll(() => control('observe'), value => value?.recorded === true
      && value.sweep_finished === true, {timeout: 25000, interval: 250, code: 'provenance_progress_not_recorded_once'});
    check(Number.isSafeInteger(completed.agent_revision) && completed.agent_revision > armed.agent_revision,
      'provenance_progress_peer_revision_lost');
    for (const am of [owner.am, ingress]) {
      const preferences = await read(am, '/preferences');
      check(preferences?.system_prompt === prompt && preferences.revision === updated.revision,
        'provenance_progress_peer_prompt_lost');
      const derived = await read(am, '/provenance');
      check(derived?.agent_id === agentId && derived.created_at === original.created_at
        && derived.creation_origin === 'legacy_unknown', 'provenance_progress_legacy_readback_invalid');
    }
  }, () => withRestoration(async () => {
    disarmed = await control('restore');
    check(disarmed?.restored === true && disarmed.configured === false, 'provenance_progress_restore_failed');
  }, async () => {
    const current = await read(owner.am, '/preferences');
    if (current.system_prompt !== baseline.system_prompt) {
      check(current.system_prompt === prompt && Number.isSafeInteger(current.revision), 'provenance_progress_prompt_restore_foreign_value');
      await patch(ingress, current.revision, baseline.system_prompt);
    }
    for (const am of [owner.am, ingress]) {
      const restored = await read(am, '/preferences');
      check(restored?.system_prompt === baseline.system_prompt && restored.prompt_pending === false,
        'provenance_progress_prompt_restore_failed');
    }
  }, recordFailure), recordFailure);
  for (const am of [owner.am, ingress]) {
    check(equal(await read(am, '/provenance'), original), 'provenance_progress_original_creation_not_restored');
  }
  return {agent_sha256: hash(agentId), ingress, owner: owner.am, owner_epoch: owner.epoch,
    overlapping_transaction_sha256: digest, known_aborts: 1, recorded: 1, original_creation_restored: true};
}

export async function provenanceUnknownCommit({adapter, api, record, recordFailure}) {
  const {agentId, sandboxId, operationId} = record;
  check(id(agentId) && id(sandboxId) && id(operationId), 'provenance_progress_lineage_required');
  const path = '/api/v1/agents/' + agentId + '/provenance';
  const read = async am => (await api.rawRequest(am, 'GET', path)).body;
  const control = progressControl(adapter, {agentId, sandboxId, operationId, unknown: true});
  const original = await read('a');
  check(original?.agent_id === agentId && original.creation_origin === 'manual'
    && equal(await read('b'), original), 'provenance_progress_commit_original_unbound');

  let receipt, transaction;
  await withRestoration(async () => {
    const armed = await control('arm');
    check(armed?.armed === true && armed.configured === true
      && /^[a-f0-9]{64}$/.test(armed.previous_sweep_sha256 ?? ''), 'provenance_progress_commit_not_armed');
    const held = await poll(() => control('sample'), value => /^[a-f0-9]{64}$/.test(value?.commit_transaction_sha256 ?? ''),
      {timeout: 20000, interval: 150, code: 'provenance_progress_commit_target_missing'});
    transaction = held.commit_transaction_sha256;
    check((await control('commit', {transaction}))?.commit_armed === true,
      'provenance_progress_commit_fault_not_armed');
    receipt = await poll(() => control('settle'), value => value?.worker_unknown === true,
      {timeout: 12000, interval: 250, code: 'provenance_progress_commit_worker_outcome_missing'});
    check(receipt.commit_acknowledgements_lost === 5, 'provenance_progress_commit_receipt_unbound');
    const completed = await poll(() => control('observe'), value => value?.recorded === true
      && value.sweep_finished === true, {timeout: 25000, interval: 250, code: 'provenance_progress_commit_not_recovered'});
    check(/^[a-f0-9]{64}$/.test(completed.sweep_sha256 ?? '')
      && completed.sweep_sha256 !== armed.previous_sweep_sha256,
    'provenance_progress_commit_sweep_reused');
    check(completed.new_sweep_receipts === 1, 'provenance_progress_commit_sweep_receipts_unbound');
    for (const am of ['a', 'b']) {
      const derived = await read(am);
      check(derived?.agent_id === agentId && derived.created_at === original.created_at
        && derived.creation_origin === 'legacy_unknown', 'provenance_progress_commit_legacy_readback_invalid');
    }
    const final = await control('observe_commit');
    check(final?.worker_unknown === true && final.commit_acknowledgements_lost === receipt.commit_acknowledgements_lost,
      'provenance_progress_commit_outcome_changed');
  }, async () => {
    const restored = await control('restore');
    check(restored?.restored === true && restored.configured === false, 'provenance_progress_commit_restore_failed');
  }, recordFailure);
  for (const am of ['a', 'b']) {
    check(equal(await read(am), original), 'provenance_progress_commit_original_not_restored');
  }
  return {agent_sha256: hash(agentId), transaction_sha256: transaction,
    commit_acknowledgements_lost: receipt.commit_acknowledgements_lost, worker_commit_outcome: 'unknown',
    new_sweep_receipts: 1, recorded: 1, original_creation_restored: true};
}
