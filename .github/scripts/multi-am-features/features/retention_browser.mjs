import {isDeepStrictEqual as equal} from 'node:util';
import {check, hash, other} from '../cma/core.mjs';
import {withRestoration} from '../failure.mjs';

const timeout = 15000;
const endpoint = '/api/v1/admin/settings';
const visit = (page, path) => page.goto(path, {waitUntil: 'domcontentloaded', timeout});

async function switchAccount(page, cookie, subject) {
  await page.context().addCookies([cookie]);
  await visit(page, '/agent-manager');
  const session = await page.evaluate(async deadline => {
    const response = await fetch('/auth/session', {credentials: 'same-origin', redirect: 'error',
      cache: 'no-store', signal: AbortSignal.timeout(deadline)});
    if (!response.ok) return null;
    const {authenticated, subject} = await response.json();
    return {authenticated, subject};
  }, timeout);
  check(session?.authenticated === true && session.subject === subject, 'retention_browser_account_unbound');
}

// The prepared browser owns the isolated context. Restore its original identity
// even when a settings write or its compensating CAS has an uncertain outcome.
export async function retentionBrowser({page, admin, ingress, ownerId, adminId, adminCookie, recordFailure, observation = {}}) {
  const origin = new URL(page.url());
  check(origin.hostname === '127.0.0.1' && ['a', 'b'].includes(ingress), 'retention_browser_local_fixture_required');
  check(typeof ownerId === 'string' && ownerId.length > 0 && typeof adminId === 'string'
    && adminId.length > 0 && ownerId !== adminId && typeof adminCookie === 'string' && adminCookie.length > 0,
  'retention_browser_distinct_accounts_required');
  const cookies = (await page.context().cookies()).filter(cookie => cookie.name === 'cma_session'
    && cookie.domain === origin.hostname && cookie.path === '/');
  check(cookies.length === 1 && cookies[0].httpOnly && cookies[0].sameSite === 'Lax'
    && cookies[0].value !== adminCookie, 'retention_browser_original_session_required');
  const [ownerCookie] = cookies;
  const reported = new Set();
  const retain = async (stage, error) => {
    if (reported.has(error)) return;
    reported.add(error);
    await recordFailure?.(stage, error);
  };
  await withRestoration(async () => {
    await switchAccount(page, {...ownerCookie, value: adminCookie}, adminId);
    await retentionRoundtrip({page, admin, ingress, recordFailure: retain, observation});
  }, async () => {
    await switchAccount(page, ownerCookie, ownerId);
    observation.account_restored = true;
  }, retain);
}

export async function retentionRoundtrip({page, admin, ingress, recordFailure, observation = {}}) {
  const peer = other(ingress);
  const read = async am => (await admin.request(am, 'GET', endpoint)).body;
  const before = await read(peer);
  const days = before?.settings?.retention?.agent_log_days;
  check(Number.isSafeInteger(before?.revision) && before.revision >= 0 && Number.isInteger(days)
    && days >= 0 && days <= 4294967295, 'retention_browser_initial_state_invalid');
  Object.assign(observation, {ingress, peer, initial_revision: before.revision,
    initial_settings_sha256: hash(JSON.stringify(before.settings)), invalid_inputs_checked: 0,
    save_outcome: 'not_submitted', settings_restored: false, settings_restoration: 'UNKNOWN'});
  const desired = structuredClone(before.settings);
  desired.retention.agent_log_days = days === 30 ? 31 : 30;
  const section = page.getByRole('region', {name: 'Platform settings', exact: true});
  const field = section.getByRole('spinbutton', {name: 'Agent log retention (days)', exact: true});
  const save = section.getByRole('button', {name: 'Save settings', exact: true});
  const origin = new URL(page.url()).origin;
  const matches = url => url.origin === origin && url.pathname === endpoint;
  let invalid = true, attempts = 0, submitting = false;
  const submissions = [];
  const guard = async route => {
    if (!['PUT', 'PATCH', 'POST', 'DELETE'].includes(route.request().method())) return route.fallback();
    attempts++;
    observation.browser_write_attempts = attempts;
    // A broken validation path must fail without changing even the disposable policy.
    if (invalid) return route.abort('blockedbyclient');
    const request = route.request(), intent = request.postDataJSON();
    submissions.push({request, intent});
    Object.assign(observation, {save_outcome: 'unknown',
      submitted_intent_sha256: hash(JSON.stringify(intent))});
    return route.fallback();
  };
  const open = async expected => {
    await visit(page, '/operations?tab=settings');
    await section.getByText('Revision ' + expected.revision, {exact: true}).waitFor({timeout});
    await section.getByRole('button', {name: 'Edit Agent log retention', exact: true}).click({timeout});
    check(await field.inputValue({timeout}) === String(expected.settings.retention.agent_log_days),
      'retention_browser_rendered_value_wrong');
  };
  await page.route(matches, guard);
  await withRestoration(async () => {
    await withRestoration(async () => {
      await open(before);
      check(await field.getAttribute('min') === '0' && await field.getAttribute('max') === '4294967295'
        && await field.getAttribute('step') === '1' && await field.getAttribute('required') !== null,
      'retention_browser_unsigned_constraints_missing');
      await save.click({trial: true, timeout});
      for (const value of ['-1', '', '1.5', '4294967296']) {
        await field.fill(value, {timeout});
        check(await field.getAttribute('aria-invalid') === 'true'
          && await field.evaluate(node => !node.validity.valid && node.validationMessage.length > 0),
        'retention_browser_invalid_input_accepted');
        await save.click({timeout});
        check(attempts === 0, 'retention_browser_invalid_input_submitted');
        const unchanged = await read(peer);
        check(unchanged.revision === before.revision && equal(unchanged.settings, before.settings),
          'retention_browser_invalid_input_changed_settings');
        observation.invalid_inputs_checked++;
      }
      await field.fill(String(desired.retention.agent_log_days), {timeout});
      check(await field.getAttribute('aria-invalid') === 'false'
        && await field.evaluate(node => node.validity.valid), 'retention_browser_valid_input_rejected');
      invalid = false;
      submitting = true;
      observation.save_outcome = 'unknown';
      const [response] = await Promise.all([
        page.waitForResponse(response => matches(new URL(response.url())) && response.request().method() === 'PUT', {timeout}),
        save.click({timeout}),
      ]);
      observation.save_status = response.status();
      observation.save_request_id = await response.headerValue('x-request-id');
      check(typeof observation.save_request_id === 'string' && observation.save_request_id.length > 0,
        'retention_browser_request_id_missing');
      check(response.status() === 200 && await response.finished() === null, 'retention_browser_save_failed');
      const submitted = response.request().postDataJSON();
      check(submissions.length === 1 && response.request() === submissions[0].request,
        'retention_browser_submitted_intent_changed');
      check(attempts === 1 && submitted.expected_revision === before.revision && equal(submitted.settings, desired),
        'retention_browser_submitted_intent_changed');
      const updated = await response.json();
      check(updated.revision === before.revision + 1 && equal(updated.settings, desired), 'retention_browser_receipt_changed');
      observation.save_outcome = 'committed';
      await section.getByText(`Settings saved at revision ${updated.revision}.`, {exact: true}).waitFor({timeout});
      const seen = await read(peer);
      check(seen.revision === updated.revision && equal(seen.settings, desired), 'retention_browser_peer_mismatch');
      Object.assign(observation, {saved_revision: updated.revision, peer_revision: seen.revision,
        saved_settings_sha256: hash(JSON.stringify(seen.settings))});
      await open(updated);
      check(attempts === 1, 'retention_browser_write_repeated');
    }, async () => {
      // Never retry the original PUT. Only a fresh read identifying this exact
      // fixture value authorizes restoration; a third-party edit is left intact.
      const current = await read(peer);
      observation.restore_checked_revision = current.revision;
      // A response error or an old-value read cannot rule out a late commit.
      // A newer durable revision fences the exact original CAS, even if its
      // transport remains unsettled. Otherwise leave cleanup explicitly unknown
      // for the enclosing disposable fixture; do not issue a speculative write.
      if (submitting || submissions.length) {
        check(submissions.length > 0 && submissions.every(({request, intent}) => request.method() === 'PUT'
          && intent.expected_revision === before.revision && equal(intent.settings, desired))
          && Number.isSafeInteger(current.revision) && current.revision > before.revision,
        'retention_browser_restore_unconfirmed');
      }
      let restoredRevision = current.revision;
      if (!equal(current.settings, before.settings)) {
        check(equal(current.settings, desired), 'retention_browser_restore_foreign_value');
        const {body: restored} = await admin.request(peer, 'PUT', endpoint,
          {body: {expected_revision: current.revision, settings: before.settings}});
        check(restored.revision === current.revision + 1 && equal(restored.settings, before.settings),
          'retention_browser_restore_receipt_changed');
        restoredRevision = restored.revision;
      }
      for (const am of [ingress, peer]) {
        const seen = await read(am);
        check(Number.isSafeInteger(seen.revision) && seen.revision >= restoredRevision
          && equal(seen.settings, before.settings), 'retention_browser_restore_not_visible');
      }
      observation.settings_restoration = 'RESTORED';
      observation.settings_restored = true;
    }, recordFailure);
  }, () => page.unroute(matches, guard), recordFailure);
}
