import test from 'node:test';
import assert from 'node:assert/strict';
import {settingsContracts} from './settings_contracts.mjs';
import {settingsFixture} from './settings_contracts.fixture.mjs';

for (const iteration of [1, 2, 3]) test(`partial settings and reset bind receipts across both managers, iteration ${iteration}`, async () => {
  const fixture = settingsFixture();
  await settingsContracts(fixture.matrix, iteration);
  assert.equal(fixture.rows[0].verdict, 'PASS');
  assert.equal(fixture.rows[0].iteration, iteration);
  assert.deepEqual(fixture.state().settings, fixture.original.settings);
  assert.deepEqual(fixture.failures, []);
  const receipts = fixture.rows[0].requests.filter(row => row.audit_record_sha256);
  assert.deepEqual(receipts.map(row => row.settings_revision), [6, 7]);
  assert.deepEqual(receipts.map(row => row.am), iteration % 2 ? ['a', 'b'] : ['b', 'a']);
  assert.ok(receipts.every(row => /^[a-f0-9]{64}$/.test(row.audit_record_sha256)));
  const restore = fixture.requests.filter(row => row.method === 'PUT');
  assert.equal(restore.length, 1);
  assert.equal(restore[0].body.expected_revision, 7);
  assert.deepEqual(restore[0].body.settings, fixture.original.settings);
});

for (const [fault, message] of [
  ['stalePeer', 'patch_peer_mismatch'], ['omittedChanged', 'patch_changed_omitted_sections'],
  ['invalidChanged', 'invalid_patch_changed_state'], ['untypedInvalid', 'invalid_patch_untyped'],
  ['staleChanged', 'stale_patch_changed_state'], ['untypedStale', 'stale_patch_untyped'],
  ['missingAudit', 'audit_missing_or_duplicated'], ['duplicateAudit', 'audit_missing_or_duplicated'],
  ['auditRequest', 'audit_missing_or_duplicated'], ['auditRevision', 'audit_receipt_mismatch'],
  ['auditActor', 'audit_receipt_mismatch'], ['auditOutcome', 'audit_receipt_mismatch'],
  ['peerAudit', 'audit_peer_mismatch'], ['summaryDetail', 'audit_summary_not_distinct'],
  ['discloseDenial', 'audit_denial_disclosed_data'], ['resetWrong', 'reset_not_defaults'],
  ['resetStaleChanged', 'stale_reset_changed_state'], ['untypedResetStale', 'stale_reset_untyped'],
  ['restoreFails', 'restore_failed'],
]) test(`settings contract rejects ${fault}`, async () => {
  const fixture = settingsFixture({[fault]: true});
  await assert.rejects(settingsContracts(fixture.matrix, 1), new RegExp(message));
  assert.equal(fixture.rows[0].verdict, 'FAIL');
});

for (const fault of ['patchBefore', 'patchAfter', 'resetBefore', 'resetAfter']) {
  test(`uncertain ${fault} preserves the refusal and restores only a recognized value`, async () => {
    const fixture = settingsFixture({[fault]: true});
    await assert.rejects(settingsContracts(fixture.matrix, 1), error => error === fixture.error);
    const writes = fixture.requests.filter(row => row.method === 'PATCH' && row.body?.retention?.agent_log_days === 91);
    assert.equal(writes.length, 1, 'the original business PATCH must not be replayed');
    const resets = fixture.requests.filter(row => row.route.endsWith('/reset'));
    assert.equal(resets.length, fault.startsWith('reset') ? 1 : 0, 'reset must not be replayed');
    const restores = fixture.requests.filter(row => row.method === 'PUT');
    assert.deepEqual(restores.map(row => row.body.expected_revision),
      fault === 'patchBefore' ? [] : [fault === 'resetAfter' ? 7 : 6]);
    assert.deepEqual(fixture.state().settings, fixture.original.settings);
    assert.equal(fixture.failures[0].error, fixture.error);
    assert.equal(fixture.rows[0].verdict, 'FAIL');
  });
}

test('foreign settings after a lost reply are not overwritten by restoration', async () => {
  const fixture = settingsFixture({patchAfter: true, foreignValue: true});
  await assert.rejects(settingsContracts(fixture.matrix, 1), error => error === fixture.error);
  assert.equal(fixture.requests.filter(row => row.method === 'PUT').length, 0);
  assert.deepEqual(fixture.failures.map(row => row.stage), ['primary', 'restoration']);
  assert.match(fixture.failures[1].error.message, /restore_foreign_value/);
});

test('a database restoration failure cannot replace the original uncertain reset', async () => {
  const fixture = settingsFixture({resetAfter: true, restoreFails: true});
  await assert.rejects(settingsContracts(fixture.matrix, 1), error => error === fixture.error);
  assert.deepEqual(fixture.failures.map(row => row.stage), ['primary', 'restoration']);
  assert.equal(fixture.failures[1].error.message, 'restore_failed');
  assert.equal(fixture.requests.filter(row => row.route.endsWith('/reset')).length, 1);
});
