import assert from 'node:assert/strict';
import test from 'node:test';
import {readFile} from 'node:fs/promises';
import {coverage, loadInventory} from '../coverage.mjs';

const read = path => readFile(new URL(path, import.meta.url), 'utf8');
const mappings = JSON.parse(await read('../case-mapping.json'));
const inventory = await loadInventory(new URL('../inventory/', import.meta.url).pathname);
const feature = inventory.find(row => row.id === 'ADM-026');
const source = {mappings, helper: await read('./report_owner_pages.mjs'),
  matrix: await read('./admin_matrix.mjs'), extended: await read('./admin_extended.mjs'),
  suite: await read('../suite.mjs'), journey: await read('../cma/journey.mjs')};

function sourceClaims({mappings, helper, matrix, extended, suite, journey}) {
  assert.deepEqual(mappings['ADM-026'], {cases: ['admin.report_owner_pages'], routing: 'both',
    minimum_runs: 3, phases: ['before_restart', 'after_restart']});
  assert.match(extended, /await super.usage\(iteration, async \(window, report\) =>/);
  assert.match(extended, /if \(window === '24h'\) await reportOwnerPages\(this, iteration, report\)/);
  assert.match(matrix, /await onReport\?\.\(window, completed\)/);
  assert.match(matrix, /if\(groups.includes\('usage'\)\) await this.usage\(i\)/);
  assert.match(suite, /const matrix = new ExtendedAdminMatrix/);
  assert.match(suite, /await matrix.run\(\{iterations: 3, groups: \['reads', 'denials', 'settings', 'triggers', 'admission', 'usage'\]/);
  for (const phase of ['before_restart', 'after_restart']) {
    assert.ok(journey.includes("step('features_" + phase + "', () => featureHook("));
  }
  for (const witness of [
    "matrix.runCase('report_owner_pages', iteration", "report.status === 'ready'", 'report.report_complete === true',
    "for (const am of ['a', 'b'])", "pages(matrix, am, report, 'sandboxes')",
    'cohort.items.length === report.summary.sandbox_count',
    'new Set(cohort.items.map(item => item.owner.subject))',
    'equal(owners.items.map(item => item.subject), expected)',
    "pages(matrix, am, report, 'owners', search)", 'expected.filter(owner => owner.startsWith(search))',
    'page.items.length <= limit', '!identities.has(identity)', '!cursors.has(page.next)',
    "await refused(matrix, am, path, 403, 'forbidden', 'user')",
    'page.as_of === report.as_of', 'page.total_count === report.summary.sandbox_count',
    "'report_owner_final_snapshot_changed'", "'report_owner_peer_cohort_mismatch'",
    'report_sha256: digest(report.report_id)', 'report_page_index: index',
  ]) assert.ok(helper.includes(witness), 'missing owner-page witness: ' + witness);
  assert.doesNotMatch(helper, /matrix.call\([^\n]*'(POST|PUT|PATCH|DELETE)'/);
}

test('owner-search mapping implements the original API-only acceptance requirements', () => {
  assert.deepEqual(feature.steps, [
    'Create a completed admin report locally or reuse an authorized report.',
    'Query owners by search with bounded cursor pagination on both AMs.',
  ]);
  assert.equal(feature.expected_result,
    'Owner pages remain tied to the report, authorized principal and complete frozen cohort.');
  sourceClaims(source);
});

for (const [name, mutate] of [
  ['removed mapping', value => { delete value.mappings['ADM-026']; }],
  ['unrelated case', value => { value.mappings['ADM-026'].cases = ['admin.admin_usage_24h']; }],
  ['declaration only', value => { value.mappings['ADM-026'] = {status: 'COMPLETE'}; }],
  ['missing phase', value => { value.mappings['ADM-026'].phases.pop(); }],
  ['fewer iterations', value => { value.mappings['ADM-026'].minimum_runs = 1; }],
  ['missing entry', value => { value.extended = value.extended.replace('await reportOwnerPages(this, iteration, report)', ''); }],
  ['missing completed callback', value => { value.matrix = value.matrix.replace('await onReport?.(window, completed)', ''); }],
  ['missing independent cohort', value => {
    value.helper = value.helper.replace('new Set(cohort.items.map(item => item.owner.subject))', 'new Set()');
  }],
  ['missing authorization', value => {
    value.helper = value.helper.replace("await refused(matrix, am, path, 403, 'forbidden', 'user')", '');
  }],
]) test(`owner-page source negative control rejects ${name}`, () => {
  const altered = structuredClone(source);
  mutate(altered);
  assert.throws(() => sourceClaims(altered), assert.AssertionError);
});

const observations = () => ['before_restart', 'after_restart'].flatMap(phase => [1, 2, 3].map(iteration =>
  ({case: 'admin.report_owner_pages', verdict: 'PASS', phase, iteration, ams: ['a', 'b']})));
const evaluate = rows => coverage([feature], {'ADM-026': mappings['ADM-026']}, rows);

test('owner-page coverage requires six distinct two-ingress observations without asserting live execution', () => {
  assert.equal(evaluate(observations()).verdict, 'PASS');
  assert.equal(evaluate([]).features[0].verdict, 'NOT_RUN');
  const blocked = coverage([feature], {'ADM-026': {...mappings['ADM-026'], blocked: 'explicit gap'}}, observations());
  assert.equal(blocked.features[0].verdict, 'BLOCKED');
  assert.equal(blocked.verdict, 'FAIL');
});

for (const [name, mutate] of [
  ['case', rows => rows.map(row => ({...row, case: 'unrelated'}))],
  ['ingress', rows => rows.map(row => ({...row, ams: ['a']}))],
  ['phase', rows => rows.filter(row => row.phase === 'before_restart')],
  ['distinct iterations', rows => rows.map(row => ({...row, iteration: 1}))],
  ['original failure', rows => [...rows, {...rows[0], verdict: 'FAIL'}]],
]) test(`owner-page result negative control rejects missing ${name}`, () => {
  const result = evaluate(mutate(observations()));
  assert.equal(result.verdict, 'FAIL');
  assert.equal(result.features[0].verdict, name === 'case' ? 'NOT_RUN' : 'FAIL');
});
