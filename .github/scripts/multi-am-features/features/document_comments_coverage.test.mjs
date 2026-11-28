import assert from 'node:assert/strict';
import test from 'node:test';
import {readFile} from 'node:fs/promises';
import {coverage, loadInventory} from '../coverage.mjs';

const read = path => readFile(new URL(path, import.meta.url), 'utf8');
const mappings = JSON.parse(await read('../case-mapping.json'));
const inventory = await loadInventory(new URL('../inventory/', import.meta.url).pathname);
const featureId = 'cma-user.documents.comments-read';
const features = inventory.filter(row => row.id === featureId);
const source = {
  mappings,
  browse: await read('./document_browse_browser.mjs'),
  helper: await read('./document_comments_read.mjs'),
  suite: await read('../suite.mjs'), browser: await read('./browser_cases.mjs'),
  journey: await read('../cma/journey.mjs'),
};

// These requirements come from the inventory's original acceptance steps, not
// from case-mapping.json. A changed declaration cannot change the test oracle.
function sourceClaims({mappings, browse, helper, suite, browser, journey}) {
  assert.deepEqual(mappings[featureId], {
    cases: ['user.documents_browser_browse'], browser: true, minimum_runs: 3,
    phases: ['before_restart', 'after_restart'], routing: 'both',
  });
  assert.match(browse, /import \{documentCommentsRead\} from '\.\/document_comments_read\.mjs'/);
  assert.match(browse, /await documentCommentsRead\(\{page, owner: admin, reader: user, ingress, documentId: shared\.id, recordFailure\}\)/);
  assert.match(browse, /foreign\.id\}\/comments`, \{allowed: \[404\]\}/);
  assert.match(browse, /GET', path \+ '\/comments', \{allowed: \[404\]\}/);
  assert.match(browser, /for \(let iteration = 1; iteration <= 3; iteration\+\+\)/);
  assert.match(browser, /for \(const am of \['a', 'b'\]\)/);
  assert.match(browser, /await browserCase\(am, iteration, 'user\.documents_browser_browse', \(\) => documentBrowse\(/);
  assert.match(suite, /createBrowserCases\(\{\s*config, user, admin, record, currentPhase: \(\) => phase/);
  assert.match(browser, /phase: currentPhase\(\)/);
  assert.match(suite, /phase = context\.phase/);
  assert.match(suite, /await sharedBrowserCases\(context\.config\.ams, context\.record\)/);
  assert.match(journey, /step\('features_before_restart', \(\) => featureHook\(/);
  assert.match(journey, /step\('features_after_restart', \(\) => featureHook\(/);
  for (const assertion of [
    "await withCommentReadFixture(context, async ({document, comments}) =>",
    "await observe({document, comments: receipts})",
    "await article.getByText(comment.author_subject, {exact: true}).waitFor({timeout})",
    "await article.getByText('Version ' + comment.document_revision, {exact: true}).waitFor({timeout})",
    "await rendered(first.items)", "await rendered(comments)",
    "'comments_read_peer_mismatch'", "'comments_read_refusal_changed_state'",
    "'comments_read_cursor_repeated_or_unfinished'", "'comments_read_submission_control_visible'",
    "'comments_read_cleanup_unconfirmed'",
  ]) assert.ok(helper.includes(assertion), 'missing acceptance witness: ' + assertion);
}

test('comment-read mapping is backed by its original acceptance steps and scheduled browser assertions', () => {
  assert.equal(features.length, 1);
  assert.deepEqual(features[0].steps, [
    'Open comments on an authorized document',
    'Load additional comments',
    'Verify author and document-revision attribution',
  ]);
  assert.equal(features[0].expected_result,
    'Only accessible comments appear and read-only access does not enable comment submission.');
  sourceClaims(source);
});

for (const [name, mutate] of [
  ['remove mapping', value => { delete value.mappings[featureId]; }],
  ['unrelated case', value => { value.mappings[featureId].cases = ['user.documents_grant_comment_revoke']; }],
  ['declaration only', value => { value.mappings[featureId] = {status: 'COMPLETE'}; }],
  ['remove browser requirement', value => { delete value.mappings[featureId].browser; }],
  ['reduce iterations', value => { value.mappings[featureId].minimum_runs = 1; }],
  ['remove phase', value => { value.mappings[featureId].phases.pop(); }],
  ['remove invocation', value => { value.browse = value.browse.replace('await documentCommentsRead(', 'await unrelated('); }],
  ['remove author witness', value => {
    value.helper = value.helper.replace('await article.getByText(comment.author_subject, {exact: true}).waitFor({timeout})', '');
  }],
  ['remove readback witness', value => { value.helper = value.helper.replace("'comments_read_peer_mismatch'", "'unrelated'"); }],
]) test(`source-claim negative control rejects ${name}`, () => {
  const altered = structuredClone(source);
  mutate(altered);
  assert.throws(() => sourceClaims(altered), assert.AssertionError);
});

const observations = () => ['before_restart', 'after_restart'].flatMap(phase =>
  [1, 2, 3].flatMap(iteration => ['a', 'b'].map(am => ({
    case: 'user.documents_browser_browse', phase, iteration, ams: [am], real_browser: true, verdict: 'PASS',
  }))));
const evaluate = rows => coverage(features, {[featureId]: mappings[featureId]}, rows);

test('comment-read coverage requires twelve distinct browser observations without claiming live execution', () => {
  const result = evaluate(observations());
  assert.equal(result.total, 1);
  assert.equal(result.verdict, 'PASS');
  assert.deepEqual(result.counts, {PASS: 1, FAIL: 0, BLOCKED: 0, NOT_RUN: 0});
  assert.equal(evaluate([]).features[0].verdict, 'NOT_RUN');
  const blocked = coverage(features, {[featureId]: {...mappings[featureId], blocked: 'explicit remaining gap'}}, observations());
  assert.equal(blocked.verdict, 'FAIL');
  assert.equal(blocked.features[0].verdict, 'BLOCKED');
});

for (const [name, mutate] of [
  ['missing case', rows => rows.map(row => ({...row, case: 'unrelated'}))],
  ['missing ingress', rows => rows.filter(row => row.ams[0] === 'a')],
  ['missing restart phase', rows => rows.filter(row => row.phase === 'before_restart')],
  ['duplicate iteration', rows => rows.map(row => ({...row, iteration: 1}))],
  ['missing browser witness', rows => rows.map((row, index) => index ? row : {...row, real_browser: false})],
  ['one original failure', rows => [...rows, {...rows[0], verdict: 'FAIL'}]],
]) test(`result-integrity negative control rejects ${name}`, () => {
  const result = evaluate(mutate(observations()));
  assert.equal(result.verdict, 'FAIL');
  assert.equal(result.counts.PASS, 0);
  assert.equal(result.features[0].verdict, name === 'missing case' ? 'NOT_RUN' : 'FAIL');
});
