import assert from 'node:assert/strict';

// Execute the journey's actual selectors, response predicate and numeric validity
// checks without starting a browser or supplying fabricated coverage observations.
export function retentionFixture(faults = {}) {
  const original = {revision: 7, settings: {retention: {agent_log_days: 90},
    inactivity: {auto_pause_enabled: false, pause_after_seconds: 900, grace_started_at: null},
    limits: {visitor_max_launches_per_day: 5}, triggers: {enabled: true}}};
  let state = structuredClone(original), loaded, draft, edited = false, saved = false;
  let handler, matcher, waiter, businessWrites = 0, restored = false;
  let cookie = {name: 'cma_session', domain: '127.0.0.1', path: '/',
    value: 'owner-fixture-session', httpOnly: true, sameSite: 'Lax'};
  const requests = [], failures = [], visited = [], values = [], accountSwitches = [];
  const origin = 'http://127.0.0.1:12345', endpoint = '/api/v1/admin/settings';
  const errors = {restore: new Error('fixture_restore_failed'), unroute: new Error('fixture_unroute_failed'),
    session: new Error('fixture_session_restore_failed')};
  const valid = () => draft !== '' && Number.isInteger(Number(draft)) && Number(draft) >= 0 && Number(draft) <= 4294967295;
  const read = am => {
    const body = structuredClone(state);
    if (faults.invalidChanges && values.length && !businessWrites) body.settings.triggers.enabled = false;
    if (faults.peerMismatch && businessWrites && !restored && am === 'b') body.settings.retention.agent_log_days++;
    if (faults.restoreInvisible && restored && am === 'a') body.settings.retention.agent_log_days++;
    return body;
  };
  const admin = {request: async (am, method, route, options = {}) => {
    assert.equal(route, endpoint);
    requests.push({am, method, body: structuredClone(options.body)});
    if (method === 'GET') return {body: read(am)};
    assert.equal(method, 'PUT');
    assert.equal(am, 'b');
    assert.equal(options.body.expected_revision, state.revision, 'restore must use the latest revision');
    assert.deepEqual(options.body.settings, original.settings, 'restore must preserve all sections');
    if (faults.restoreFailure) throw errors.restore;
    state = {revision: state.revision + 1, settings: structuredClone(options.body.settings)};
    restored = true;
    const body = structuredClone(state);
    if (faults.restoreReceipt) body.revision--;
    return {status: 200, body};
  }};
  const request = (method, body) => ({method: () => method, postDataJSON: () => structuredClone(body)});
  const submit = async () => {
    if (!valid() && !faults.invalidSubmitted) return;
    const body = {expected_revision: loaded.revision, settings: structuredClone(loaded.settings)};
    body.settings.retention.agent_log_days = Number(draft);
    if (faults.wrongSubmit) body.settings.triggers.enabled = false;
    const req = request('PUT', body);
    assert.ok(matcher(new URL(origin + endpoint)));
    let aborted = false;
    await handler({request: () => req, abort: async () => { aborted = true; }, fallback: async () => {}});
    if (aborted) return;
    businessWrites++;
    if (faults.extraMutation) await handler({request: () => req, fallback: async () => {}});
    const status = faults.status ?? 200;
    if (status === 200 || faults.commitOnFailure) {
      state = {revision: state.revision + 1, settings: structuredClone(body.settings)};
    }
    const receipt = structuredClone(state);
    if (faults.receiptMismatch) receipt.revision++;
    if (faults.foreignValue) state.settings.limits.visitor_max_launches_per_day++;
    const response = {url: () => origin + endpoint, request: () => req, status: () => status,
      headerValue: async name => { assert.equal(name, 'x-request-id'); return faults.missingRequest ? null : 'fixture-request'; },
      finished: async () => faults.incomplete ? 'connection_closed' : null,
      json: async () => structuredClone(receipt)};
    assert.equal(waiter.predicate({...response, request: () => request('GET')}), false);
    assert.equal(waiter.predicate({...response, url: () => origin + '/unrelated'}), false);
    assert.equal(waiter.predicate(response), true);
    if (status === 200) { loaded = receipt; saved = true; }
    waiter.resolve(response);
  };
  const field = {
    inputValue: async () => { assert.ok(edited); return faults.rendered ? '0' : draft; },
    fill: async value => { assert.ok(edited); draft = value; values.push(value); },
    getAttribute: async name => {
      const attrs = {min: '0', max: '4294967295', step: '1', required: ''};
      if (name === 'aria-invalid') return faults.aria ? 'false' : String(!valid());
      return faults.constraints ? null : attrs[name];
    },
    evaluate: async callback => callback({validity: {valid: faults.validity ? true : valid()},
      validationMessage: valid() ? '' : 'Enter a valid whole number.'}),
  };
  const locator = (role, options) => {
    assert.equal(options.exact, true);
    if (role === 'region') {
      assert.equal(options.name, 'Platform settings');
      return {getByRole: locator, getByText: (text, options) => ({waitFor: async () => {
        assert.equal(options.exact, true);
        if (text.startsWith('Revision ')) assert.equal(text, 'Revision ' + loaded.revision);
        else { assert.ok(saved); assert.equal(text, `Settings saved at revision ${loaded.revision}.`); }
      }})};
    }
    if (role === 'spinbutton') { assert.equal(options.name, 'Agent log retention (days)'); return field; }
    assert.equal(role, 'button');
    if (options.name === 'Edit Agent log retention') return {click: async () => { edited = true; }};
    assert.equal(options.name, 'Save settings');
    return {click: async options => {
      if (faults.blockedSave) throw new Error('fixture_save_unavailable');
      if (!options?.trial) await submit();
    }};
  };
  const page = {
    url: () => (faults.remote ? 'https://example.test' : origin) + '/agent-manager',
    context: () => ({cookies: async () => faults.missingCookie ? [] : [structuredClone(cookie)],
      addCookies: async ([next]) => {
        if (faults.sessionRestore && next.value === 'owner-fixture-session') throw errors.session;
        cookie = structuredClone(next); accountSwitches.push(cookie.value);
      }}),
    goto: async path => {
      assert.ok(['/agent-manager', '/operations?tab=settings'].includes(path));
      visited.push(path); loaded = structuredClone(state); draft = String(loaded.settings.retention.agent_log_days);
      edited = false; saved = false;
    },
    evaluate: async () => ({authenticated: true, subject: faults.identity ? 'unrelated'
      : cookie.value === 'admin-fixture-session' ? 'fixture-admin' : 'fixture-owner'}),
    getByRole: locator,
    route: async (match, run) => {
      assert.equal(match(new URL(origin + '/unrelated')), false);
      assert.equal(match(new URL('http://127.0.0.1:54321' + endpoint)), false);
      matcher = match; handler = run;
      await run({request: () => request('GET'), fallback: async () => {}});
    },
    unroute: async (match, run) => {
      assert.equal(match, matcher); assert.equal(run, handler);
      handler = undefined;
      if (faults.unrouteFailure) throw errors.unroute;
    },
    waitForResponse: predicate => new Promise(resolve => { waiter = {predicate, resolve}; }),
  };
  return {original, requests, failures, visited, values, accountSwitches, errors,
    get state() { return state; }, get businessWrites() { return businessWrites; },
    get installed() { return handler !== undefined; },
    context: {page, admin, ingress: 'a', ownerId: 'fixture-owner', adminId: 'fixture-admin',
      adminCookie: 'admin-fixture-session', observation: {}, recordFailure: async (stage, error) => failures.push({stage, error})},
  };
}
