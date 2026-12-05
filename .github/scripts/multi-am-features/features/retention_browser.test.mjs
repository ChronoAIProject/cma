import assert from 'node:assert/strict';
import test from 'node:test';
import {retentionBrowser} from './retention_browser.mjs';
import {retentionFixture} from './retention_browser.fixture.mjs';

const execute = fixture => retentionBrowser(fixture.context);

test('retention browser rejects invalid inputs then saves once, reloads and restores all settings by fresh CAS', async () => {
  const fixture = retentionFixture();
  await execute(fixture);
  assert.deepEqual(fixture.values, ['-1', '', '1.5', '4294967296', '30']);
  assert.equal(fixture.businessWrites, 1);
  assert.equal(fixture.visited.filter(path => path.startsWith('/operations')).length, 2);
  assert.deepEqual(fixture.state, {revision: 9, settings: fixture.original.settings});
  assert.deepEqual(fixture.requests.filter(row => row.method === 'PUT'), [{am: 'b', method: 'PUT',
    body: {expected_revision: 8, settings: fixture.original.settings}}]);
  assert.deepEqual(fixture.accountSwitches, ['admin-fixture-session', 'owner-fixture-session']);
  assert.deepEqual(fixture.failures, []);
  assert.equal(fixture.installed, false);
  assert.equal(fixture.context.observation.invalid_inputs_checked, 4);
  assert.equal(fixture.context.observation.save_request_id, 'fixture-request');
  assert.equal(fixture.context.observation.saved_revision, 8);
  assert.equal(fixture.context.observation.peer_revision, 8);
  assert.equal(fixture.context.observation.settings_restored, true);
  assert.equal(fixture.context.observation.account_restored, true);
});

for (const [name, faults, expected] of [
  ['wrong rendered value', {rendered: true}, 'rendered_value_wrong'],
  ['missing unsigned constraints', {constraints: true}, 'unsigned_constraints_missing'],
  ['missing accessible invalid state', {aria: true}, 'invalid_input_accepted'],
  ['invalid native validity', {validity: true}, 'invalid_input_accepted'],
  ['invalid submission attempt', {invalidSubmitted: true}, 'invalid_input_submitted'],
  ['invalid input changes another section', {invalidChanges: true}, 'invalid_input_changed_settings'],
  ['unavailable save', {blockedSave: true}, 'fixture_save_unavailable'],
  ['altered settings payload', {wrongSubmit: true}, 'submitted_intent_changed'],
  ['duplicate browser write', {extraMutation: true}, 'submitted_intent_changed'],
  ['missing request receipt', {missingRequest: true}, 'request_id_missing'],
  ['wrong acknowledgement', {receiptMismatch: true}, 'receipt_changed'],
  ['unconfirmed response body', {incomplete: true}, 'save_failed'],
  ['missing peer value', {peerMismatch: true}, 'peer_mismatch'],
  ['restoration receipt mismatch', {restoreReceipt: true}, 'restore_receipt_changed'],
  ['restoration not visible', {restoreInvisible: true}, 'restore_not_visible'],
  ['unconfirmed account', {identity: true}, 'account_unbound'],
  ['remote origin', {remote: true}, 'local_fixture_required'],
  ['missing session', {missingCookie: true}, 'original_session_required'],
]) test(`retention negative control rejects ${name}`, async () => {
  const fixture = retentionFixture(faults);
  await assert.rejects(execute(fixture), new RegExp(expected));
  assert.equal(fixture.installed, false);
  if (!faults.remote && !faults.missingCookie) assert.equal(fixture.accountSwitches.at(-1), 'owner-fixture-session');
});

for (const commitOnFailure of [false, true]) {
  test(`uncertain save is never retried; committed=${commitOnFailure} controls the restoration CAS`, async () => {
    const fixture = retentionFixture({status: 503, commitOnFailure});
    await assert.rejects(execute(fixture), /retention_browser_save_failed/);
    assert.equal(fixture.businessWrites, 1);
    assert.equal(fixture.requests.filter(row => row.method === 'PUT').length, commitOnFailure ? 1 : 0);
    assert.deepEqual(fixture.state.settings, fixture.original.settings);
    assert.deepEqual(fixture.failures.map(row => row.stage), commitOnFailure ? ['primary'] : ['primary', 'restoration']);
    assert.equal(fixture.context.observation.settings_restored, commitOnFailure);
    assert.equal(fixture.context.observation.settings_restoration, commitOnFailure ? 'RESTORED' : 'UNKNOWN');
    assert.equal(fixture.installed, false);
  });
}

test('a third-party edit is preserved after an uncertain save', async () => {
  const fixture = retentionFixture({status: 503, commitOnFailure: true, foreignValue: true});
  await assert.rejects(execute(fixture), /retention_browser_save_failed/);
  assert.equal(fixture.requests.filter(row => row.method === 'PUT').length, 0);
  assert.equal(fixture.state.settings.limits.visitor_max_launches_per_day, 6);
  assert.deepEqual(fixture.failures.map(row => [row.stage, row.error.message]), [
    ['primary', 'retention_browser_save_failed'], ['restoration', 'retention_browser_restore_foreign_value'],
  ]);
});

test('settings, route and session cleanup failures retain the original save failure separately', async () => {
  const fixture = retentionFixture({status: 503, commitOnFailure: true,
    restoreFailure: true, unrouteFailure: true, sessionRestore: true});
  await assert.rejects(execute(fixture), /retention_browser_save_failed/);
  assert.deepEqual(fixture.failures.map(row => [row.stage, row.error.message]), [
    ['primary', 'retention_browser_save_failed'], ['restoration', 'fixture_restore_failed'],
    ['restoration', 'fixture_unroute_failed'], ['restoration', 'fixture_session_restore_failed'],
  ]);
  assert.equal(fixture.businessWrites, 1);
  assert.equal(fixture.installed, false);
});

test('cleanup failure alone cannot become a successful browser observation', async () => {
  const fixture = retentionFixture({unrouteFailure: true});
  await assert.rejects(execute(fixture), error => error === fixture.errors.unroute);
  assert.deepEqual(fixture.failures.map(row => row.stage), ['restoration']);
  assert.deepEqual(fixture.state.settings, fixture.original.settings);
});

test('identical accounts are rejected before switching or writing', async () => {
  const fixture = retentionFixture();
  fixture.context.adminId = fixture.context.ownerId;
  await assert.rejects(execute(fixture), /distinct_accounts_required/);
  assert.deepEqual(fixture.accountSwitches, []);
  assert.deepEqual(fixture.requests, []);
});

test('browser recorder preserves current phase and partial retention evidence on failure', async () => {
  const {createBrowserCases} = await import('./browser_cases.mjs');
  const rows = [];
  let phase = 'before_restart';
  const {browserCase} = createBrowserCases({config: {}, record: async row => rows.push(row), currentPhase: () => phase});
  const good = retentionFixture();
  await browserCase('a', 1, 'admin.settings_retention_browser', row =>
    retentionBrowser({...good.context, observation: row.retention = {}}));
  phase = 'after_restart';
  const failed = retentionFixture({status: 503, commitOnFailure: true});
  await assert.rejects(browserCase('b', 2, 'admin.settings_retention_browser', row =>
    retentionBrowser({...failed.context, observation: row.retention = {}})), /retention_browser_save_failed/);
  assert.deepEqual(rows.map(row => [row.phase, row.iteration, row.verdict, row.ams]), [
    ['before_restart', 1, 'PASS', ['a']], ['after_restart', 2, 'FAIL', ['b']],
  ]);
  assert.equal(rows[0].retention.saved_revision, 8);
  assert.equal(rows[1].retention.save_status, 503);
  assert.equal(rows[1].retention.settings_restored, true);
});
