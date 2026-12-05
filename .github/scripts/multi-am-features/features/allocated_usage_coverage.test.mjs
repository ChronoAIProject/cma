import assert from 'node:assert/strict';
import test from 'node:test';
import {readFile} from 'node:fs/promises';
import {coverage, loadInventory} from '../coverage.mjs';

const read = path => readFile(new URL(path, import.meta.url), 'utf8');
const mappings = JSON.parse(await read('../case-mapping.json'));
const inventory = await loadInventory(new URL('../inventory/', import.meta.url).pathname);
const feature = inventory.find(row => row.id === 'ADM-027');
const source = {mappings, helper: await read('./allocated_usage.mjs'),
  matrix: await read('./admin_matrix.mjs'), extended: await read('./admin_extended.mjs'),
  suite: await read('../suite.mjs'), journey: await read('../cma/journey.mjs')};

function sourceClaims({mappings, helper, matrix, extended, suite, journey}) {
  assert.deepEqual(mappings['ADM-027'], {cases: ['admin.allocated_usage_reconciliation'], routing: 'both',
    minimum_runs: 3, phases: ['before_restart', 'after_restart']});
  assert.match(extended, /await super.reads\(iteration, verifyRuntimeInventory\);\s*await allocatedUsage\(this, iteration\)/);
  assert.match(matrix, /if\(groups.includes\('reads'\)\) await this.reads\(i, verifyRuntimeInventory\)/);
  assert.match(suite, /const matrix = new ExtendedAdminMatrix/);
  assert.match(suite, /await matrix.run\(\{iterations: 3, groups: \['reads'/);
  for (const phase of ['before_restart', 'after_restart']) {
    assert.ok(journey.includes("step('features_" + phase + "', () => featureHook("));
  }
  for (const witness of [
    "matrix.runCase('allocated_usage_reconciliation', iteration", "for (const am of ['a', 'b'])",
    "const base = '/api/v1/admin/usage'", "value?.measurement === 'allocated_resource_time'",
    'value.sandbox_count === rows.length', 'value.running_count === rows.filter(row => row.allocation.running).length',
    'value.incomplete_lifecycle_count === rows.filter(row => !row.complete_lifecycle).length',
    'value.tracking_started_at ===', 'const expected = at(rows, value.as_of)',
    'value.totals[key] === expected[key]', 'row.totals[key] + rate[index] * (timestamp - row.as_of)',
    'Math.abs(value[unit] - expected)', "'allocated_usage_projection_overflow'",
    'value.items.length <= 25', '!identities.has(row.sandbox_id)', '!cursors.has(value.next)',
    "matrix.call(am, 'GET', route, undefined, [403], 'user')",
    'row.owner === owner', 'const selected = await scope(matrix, am, owner)',
    "'allocated_usage_filtered_cohort_mismatch'", "'allocated_usage_peer_cohort_mismatch'",
    "'allocated_usage_empty_scope_not_empty'", 'usage_observation_sha256: hash(JSON.stringify(value))',
  ]) assert.ok(helper.includes(witness), 'missing allocated-usage witness: ' + witness);
  assert.doesNotMatch(helper, /matrix.call\([^\n]*'(POST|PUT|PATCH|DELETE)'|\/metrics/);
}

test('allocation mapping retains the original lifetime totals and authorized inventory requirements', () => {
  assert.deepEqual(feature.steps, [
    'Read overall totals and owner-filtered totals.',
    'Page allocated Sandbox records and reconcile counts/totals with their documented as_of time.',
  ]);
  assert.equal(feature.expected_result,
    'Allocated resource-time summaries remain available independently of measured reports and enforce read_all_sandboxes.');
  sourceClaims(source);
});

test('allocation time and unit oracles agree with the public projection and retained-home semantics', async () => {
  const projection = await read('../../../../api/crates/layer1-public/src/rest/sandbox_usage.rs');
  const model = await read('../../../../api/crates/layer2-core/src/sandbox_usage.rs');
  for (const [raw, divisor] of [['cpu_millis_seconds', '3_600_000.0'],
    ['memory_mib_seconds', '3_686_400.0'], ['disk_gib_seconds', '3_600.0']]) {
    assert.ok(projection.includes(`value.${raw} as f64 / ${divisor}`));
  }
  assert.ok(model.includes('uptime_seconds: if self.running { seconds } else { 0 }'));
  assert.ok(model.includes('disk_gib_seconds: product(self.disk_gib)?'));
  assert.ok(model.includes('self.current_allocation().usage('));
});

for (const [name, mutate] of [
  ['removed mapping', value => { delete value.mappings['ADM-027']; }],
  ['unrelated case', value => { value.mappings['ADM-027'].cases = ['admin.admin_usage_24h']; }],
  ['declaration only', value => { value.mappings['ADM-027'] = {status: 'COMPLETE'}; }],
  ['missing phase', value => { value.mappings['ADM-027'].phases.pop(); }],
  ['fewer iterations', value => { value.mappings['ADM-027'].minimum_runs = 1; }],
  ['missing entry', value => { value.extended = value.extended.replace('await allocatedUsage(this, iteration)', ''); }],
  ['missing raw reconciliation', value => { value.helper = value.helper.replace('value.totals[key] === expected[key]', 'true'); }],
  ['missing time alignment', value => { value.helper = value.helper.replace('(timestamp - row.as_of)', '0'); }],
  ['missing authorization', value => {
    value.helper = value.helper.replace("matrix.call(am, 'GET', route, undefined, [403], 'user')", 'undefined');
  }],
]) test(`allocation source negative control rejects ${name}`, () => {
  const altered = structuredClone(source);
  mutate(altered);
  assert.throws(() => sourceClaims(altered), assert.AssertionError);
});

const observations = () => ['before_restart', 'after_restart'].flatMap(phase => [1, 2, 3].map(iteration =>
  ({case: 'admin.allocated_usage_reconciliation', verdict: 'PASS', phase, iteration, ams: ['a', 'b']})));
const evaluate = rows => coverage([feature], {'ADM-027': mappings['ADM-027']}, rows);

test('allocation coverage requires six distinct two-ingress observations without claiming live execution', () => {
  assert.equal(evaluate(observations()).verdict, 'PASS');
  assert.equal(evaluate([]).features[0].verdict, 'NOT_RUN');
  const blocked = coverage([feature], {'ADM-027': {...mappings['ADM-027'], blocked: 'explicit gap'}}, observations());
  assert.equal(blocked.features[0].verdict, 'BLOCKED');
  assert.equal(blocked.verdict, 'FAIL');
});

for (const [name, mutate] of [
  ['case', rows => rows.map(row => ({...row, case: 'unrelated'}))],
  ['ingress', rows => rows.map(row => ({...row, ams: ['a']}))],
  ['phase', rows => rows.filter(row => row.phase === 'before_restart')],
  ['distinct iterations', rows => rows.map(row => ({...row, iteration: 1}))],
  ['original failure', rows => [...rows, {...rows[0], verdict: 'FAIL'}]],
]) test(`allocation result negative control rejects missing ${name}`, () => {
  const result = evaluate(mutate(observations()));
  assert.equal(result.verdict, 'FAIL');
  assert.equal(result.features[0].verdict, name === 'case' ? 'NOT_RUN' : 'FAIL');
});
