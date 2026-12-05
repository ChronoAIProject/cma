import assert from 'node:assert/strict';
import test from 'node:test';
import {retentionBrowser} from './retention_browser.mjs';
import {retentionFixture} from './retention_browser.fixture.mjs';

// Hold the exact accepted command, including its CAS, beyond the response.
// Releasing it does not introduce a retry or an unrelated writer.
function pendingOriginal(faults = {}) {
  const fixture = retentionFixture({status: 503, ...faults});
  const {page} = fixture.context;
  const route = page.route, unroute = page.unroute;
  let pending, wrapped;
  page.route = async (matches, guard) => {
    wrapped = requestRoute => guard({...requestRoute, fallback: async () => {
      if (requestRoute.request().method() === 'PUT') {
        assert.equal(pending, undefined);
        const body = requestRoute.request().postDataJSON();
        pending = () => {
          if (fixture.state.revision !== body.expected_revision) return false;
          Object.assign(fixture.state, {revision: body.expected_revision + 1,
            settings: structuredClone(body.settings)});
          return true;
        };
      }
      return requestRoute.fallback();
    }});
    return route(matches, wrapped);
  };
  page.unroute = matches => unroute(matches, wrapped);
  return {fixture, commit: () => { assert.equal(typeof pending, 'function'); return pending(); }};
}

test('old readback cannot confirm restoration while the original accepted PUT can still commit', async () => {
  const {fixture, commit} = pendingOriginal();
  await assert.rejects(retentionBrowser(fixture.context), /retention_browser_save_failed/);
  assert.equal(fixture.context.observation.settings_restored, false);
  assert.equal(fixture.context.observation.settings_restoration, 'UNKNOWN');
  assert.equal(fixture.context.observation.save_outcome, 'unknown');
  assert.match(fixture.context.observation.submitted_intent_sha256, /^[a-f0-9]{64}$/);
  assert.deepEqual(fixture.failures.map(row => [row.stage, row.error.message]), [
    ['primary', 'retention_browser_save_failed'],
    ['restoration', 'retention_browser_restore_unconfirmed'],
  ]);
  assert.equal(fixture.context.observation.account_restored, true);
  assert.equal(fixture.installed, false);
  assert.equal(fixture.businessWrites, 1);
  assert.equal(fixture.requests.filter(row => row.method === 'PUT').length, 0);
  assert.equal(commit(), true);
  assert.equal(fixture.state.settings.retention.agent_log_days, 30);
  assert.equal(fixture.context.observation.settings_restored, false);
});

test('a late commit observed during cleanup is compensated with the current CAS', async () => {
  const {fixture, commit} = pendingOriginal();
  const request = fixture.context.admin.request;
  fixture.context.admin.request = async (...args) => {
    if (fixture.businessWrites && args[1] === 'GET' && fixture.state.revision === 7) assert.equal(commit(), true);
    return request(...args);
  };
  await assert.rejects(retentionBrowser(fixture.context), /retention_browser_save_failed/);
  assert.deepEqual(fixture.state, {revision: 9, settings: fixture.original.settings});
  assert.deepEqual(fixture.requests.filter(row => row.method === 'PUT').map(row => row.body.expected_revision), [8]);
  assert.equal(fixture.context.observation.settings_restored, true);
  assert.equal(fixture.businessWrites, 1);
  assert.equal(commit(), false, 'the restoration revision fences any later completion of the same original command');
});

test('a blocked request known not to reach the server needs no compensating write', async () => {
  const fixture = retentionFixture({invalidSubmitted: true});
  await assert.rejects(retentionBrowser(fixture.context), /retention_browser_invalid_input_submitted/);
  assert.equal(fixture.businessWrites, 0);
  assert.deepEqual(fixture.state, fixture.original);
  assert.equal(fixture.context.observation.save_outcome, 'not_submitted');
  assert.equal(fixture.context.observation.settings_restored, true);
  assert.equal(fixture.requests.filter(row => row.method === 'PUT').length, 0);
});

test('a response wait failure cannot turn old readback into a confirmed abort', async () => {
  const {fixture, commit} = pendingOriginal();
  const wait = fixture.context.page.waitForResponse;
  const timeout = new Error('fixture_response_wait_timeout');
  fixture.context.page.waitForResponse = (...args) => wait(...args).then(() => { throw timeout; });
  await assert.rejects(retentionBrowser(fixture.context), error => error === timeout);
  assert.equal(fixture.context.observation.settings_restored, false);
  assert.equal(fixture.context.observation.settings_restoration, 'UNKNOWN');
  assert.equal(fixture.context.observation.save_status, undefined);
  assert.equal(fixture.context.observation.account_restored, true);
  assert.equal(fixture.installed, false);
  assert.equal(commit(), true);
  assert.equal(fixture.businessWrites, 1);
});

test('a save attempt without an observed request cannot claim confirmed restoration', async () => {
  const fixture = retentionFixture();
  fixture.context.page.waitForResponse = () => { throw new Error('fixture_response_wait_unavailable'); };
  await assert.rejects(retentionBrowser(fixture.context), /fixture_response_wait_unavailable/);
  assert.equal(fixture.context.observation.save_outcome, 'unknown');
  assert.equal(fixture.context.observation.settings_restored, false);
  assert.equal(fixture.context.observation.settings_restoration, 'UNKNOWN');
  assert.equal(fixture.context.observation.account_restored, true);
  assert.equal(fixture.installed, false);
});

test('a newer restoration revision fences the original CAS without another write', async () => {
  const {fixture, commit} = pendingOriginal();
  const request = fixture.context.admin.request;
  fixture.context.admin.request = async (...args) => {
    if (fixture.businessWrites && fixture.state.revision === 7) {
      assert.equal(commit(), true);
      Object.assign(fixture.state, {revision: 9, settings: structuredClone(fixture.original.settings)});
    }
    return request(...args);
  };
  await assert.rejects(retentionBrowser(fixture.context), /retention_browser_save_failed/);
  assert.equal(fixture.context.observation.settings_restored, true);
  assert.equal(fixture.context.observation.restore_checked_revision, 9);
  assert.equal(fixture.requests.filter(row => row.method === 'PUT').length, 0);
  assert.equal(commit(), false);
});

test('stale old-value reads after compensation do not prove restoration visibility', async () => {
  const fixture = retentionFixture();
  const request = fixture.context.admin.request;
  fixture.context.admin.request = async (...args) => {
    const result = await request(...args);
    return fixture.state.revision === 9 && args[1] === 'GET'
      ? {body: structuredClone(fixture.original)} : result;
  };
  await assert.rejects(retentionBrowser(fixture.context), /retention_browser_restore_not_visible/);
  assert.equal(fixture.context.observation.settings_restored, false);
  assert.equal(fixture.businessWrites, 1);
});

test('an uncertain original write remains separate from route and session restoration failures', async () => {
  const {fixture, commit} = pendingOriginal({unrouteFailure: true, sessionRestore: true});
  await assert.rejects(retentionBrowser(fixture.context), /retention_browser_save_failed/);
  assert.deepEqual(fixture.failures.map(row => [row.stage, row.error.message]), [
    ['primary', 'retention_browser_save_failed'],
    ['restoration', 'retention_browser_restore_unconfirmed'],
    ['restoration', 'fixture_unroute_failed'],
    ['restoration', 'fixture_session_restore_failed'],
  ]);
  assert.equal(fixture.context.observation.settings_restoration, 'UNKNOWN');
  assert.equal(fixture.context.observation.settings_restored, false);
  assert.equal(fixture.context.observation.account_restored, undefined);
  assert.equal(fixture.installed, false);
  assert.equal(commit(), true);
});
