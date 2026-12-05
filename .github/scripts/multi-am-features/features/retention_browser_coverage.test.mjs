import assert from 'node:assert/strict';
import test from 'node:test';
import {readFile} from 'node:fs/promises';
import {coverage, loadInventory} from '../coverage.mjs';

const read = path => readFile(new URL(path, import.meta.url), 'utf8');
const mappings = JSON.parse(await read('../case-mapping.json'));
const inventory = await loadInventory(new URL('../inventory/', import.meta.url).pathname);
const feature = inventory.find(row => row.id === 'ADM-044');
const source = {mappings, helper: await read('./retention_browser.mjs'),
  browser: await read('./browser_cases.mjs'), suite: await read('../suite.mjs'), journey: await read('../cma/journey.mjs')};

function sourceClaims({mappings, helper, browser, suite, journey}) {
  assert.deepEqual(mappings['ADM-044'], {cases: ['admin.settings_retention_browser'], browser: true,
    minimum_runs: 3, routing: 'both', phases: ['before_restart', 'after_restart']});
  assert.match(suite, /createBrowserCases\(\{\s*config, user, admin, record, currentPhase: \(\) => phase/);
  assert.match(suite, /phase = context\.phase/);
  assert.match(suite, /await sharedBrowserCases\(context\.config\.ams, context\.record\)/);
  assert.match(browser, /for \(let iteration = 1; iteration <= 3; iteration\+\+\)/);
  assert.match(browser, /for \(const am of \['a', 'b'\]\)/);
  assert.match(browser, /await browser\.forIngress\(am, async \(\{page\}\) =>/);
  assert.match(browser, /await browserCase\(am, iteration, 'admin\.settings_retention_browser', row => retentionBrowser\(/);
  assert.match(browser, /page, admin, ingress: am, observation: row\.retention = \{\}, ownerId: config\.owner_id/);
  assert.match(browser, /adminCookie: config\.recipient_browser_session_cookie/);
  assert.match(browser, /phase: currentPhase\(\), iteration, ams: \[am\], real_browser: true/);
  for (const phase of ['before_restart', 'after_restart']) {
    assert.ok(journey.includes("step('features_" + phase + "', () => featureHook("));
  }
  for (const witness of [
    "'/operations?tab=settings'", "'Agent log retention (days)'", "'Edit Agent log retention'",
    "session.subject === subject", "observation.save_request_id = await response.headerValue('x-request-id')", "switchAccount(page, ownerCookie, ownerId)",
    "['-1', '', '1.5', '4294967296']", "node.validity.valid", "node.validationMessage.length > 0",
    "field.getAttribute('aria-invalid') === 'true'", "if (invalid) return route.abort('blockedbyclient')",
    "attempts === 0", "unchanged.revision === before.revision && equal(unchanged.settings, before.settings)",
    "response.request().method() === 'PUT'", "response.status() === 200 && await response.finished() === null",
    "attempts === 1 && submitted.expected_revision === before.revision && equal(submitted.settings, desired)",
    "updated.revision === before.revision + 1 && equal(updated.settings, desired)",
    "seen.revision === updated.revision && equal(seen.settings, desired)", "await open(updated)",
    "check(equal(current.settings, desired), 'retention_browser_restore_foreign_value')",
    "expected_revision: current.revision, settings: before.settings", "for (const am of [ingress, peer])",
    "'retention_browser_restore_not_visible'", "() => page.unroute(matches, guard)",
  ]) assert.ok(helper.includes(witness), 'missing retention acceptance witness: ' + witness);
}

test('retention mapping preserves original unsigned-input, peer-readback and fresh-CAS requirements', () => {
  assert.equal(inventory.length, 275);
  assert.deepEqual(feature.steps, [
    'Change agent_log_days in a local disposable policy and test unsigned-number validation.',
    'Read back from the other AM; restore the original local settings via fresh revision CAS.',
  ]);
  assert.equal(feature.expected_result,
    'Revisioned retention value persists; invalid input does not save or erase other settings.');
  sourceClaims(source);
});

for (const [name, mutate] of [
  ['missing mapping', value => { delete value.mappings['ADM-044']; }],
  ['unrelated case', value => { value.mappings['ADM-044'].cases = ['admin.settings_read']; }],
  ['declaration only', value => { value.mappings['ADM-044'] = {status: 'COMPLETE'}; }],
  ['no browser requirement', value => { delete value.mappings['ADM-044'].browser; }],
  ['missing phase', value => { value.mappings['ADM-044'].phases.pop(); }],
  ['fewer repetitions', value => { value.mappings['ADM-044'].minimum_runs = 1; }],
  ['missing runner', value => { value.browser = value.browser.replace('row => retentionBrowser(', 'row => unrelated('); }],
  ['missing invalid-write assertion', value => { value.helper = value.helper.replace('attempts === 0', 'true'); }],
  ['missing peer readback', value => { value.helper = value.helper.replace('equal(seen.settings, desired)', 'true'); }],
  ['missing foreign-value guard', value => { value.helper = value.helper.replace('equal(current.settings, desired)', 'true'); }],
  ['stale restoration revision', value => { value.helper = value.helper.replace('expected_revision: current.revision', 'expected_revision: before.revision'); }],
]) test(`retention source negative control rejects ${name}`, () => {
  const altered = structuredClone(source);
  mutate(altered);
  assert.throws(() => sourceClaims(altered), assert.AssertionError);
});

const observations = () => ['before_restart', 'after_restart'].flatMap(phase =>
  [1, 2, 3].flatMap(iteration => ['a', 'b'].map(am => ({case: 'admin.settings_retention_browser',
    phase, iteration, ams: [am], real_browser: true, verdict: 'PASS'}))));
const evaluate = rows => coverage([feature], {'ADM-044': mappings['ADM-044']}, rows);

test('retention coverage requires twelve browser observations without claiming a live run', () => {
  assert.equal(evaluate(observations()).verdict, 'PASS');
  assert.equal(evaluate([]).features[0].verdict, 'NOT_RUN');
  const blocked = coverage([feature], {'ADM-044': {...mappings['ADM-044'], blocked: 'explicit gap'}}, observations());
  assert.equal(blocked.verdict, 'FAIL');
  assert.equal(blocked.features[0].verdict, 'BLOCKED');
});

for (const [name, mutate] of [
  ['case', rows => rows.map(row => ({...row, case: 'unrelated'}))],
  ['ingress', rows => rows.filter(row => row.ams[0] === 'a')],
  ['phase', rows => rows.filter(row => row.phase === 'before_restart')],
  ['distinct iterations', rows => rows.map(row => ({...row, iteration: 1}))],
  ['browser witness', rows => rows.map(row => ({...row, real_browser: false}))],
  ['original failure', rows => [...rows, {...rows[0], verdict: 'FAIL'}]],
]) test(`retention result negative control rejects missing ${name}`, () => {
  const result = evaluate(mutate(observations()));
  assert.equal(result.verdict, 'FAIL');
  assert.equal(result.features[0].verdict, name === 'case' ? 'NOT_RUN' : 'FAIL');
});
