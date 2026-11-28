import assert from 'node:assert/strict';
import test from 'node:test';
import {documentCommentsRead, withCommentReadFixture} from './document_comments_read.mjs';
import {commentPage, commentReadFixture} from './document_comments_read.fixture.mjs';

for (const ingress of ['a', 'b']) test(`comment reads bind both pages and read-only access through ${ingress}`, async () => {
  const fixture = commentReadFixture(), browser = commentPage(fixture);
  fixture.context.ingress = ingress;
  await documentCommentsRead({page: browser.page, ...fixture.context});
  assert.deepEqual(browser.cursors, [null, 'opaque-page-2']);
  assert.equal(browser.reads.filter(value => value === 'comment-owner').length, 3);
  assert.equal(browser.reads.filter(value => value === 'Version 2').length, 3);
  assert.equal(browser.installed, false);
  assert.deepEqual(fixture.comments, []);
  assert.deepEqual(fixture.failures, []);
  assert.equal(fixture.requests.filter(row => row.role === 'owner' && row.method === 'POST').length, 2);
  assert.deepEqual(fixture.requests.filter(row => row.role === 'reader' && row.method === 'POST')
    .map(row => row.am).sort(), ['a', 'b']);
  assert.deepEqual(fixture.requests.filter(row => row.method === 'DELETE').map(row => row.body.expected_revision), [9, 10]);
});

for (const [name, fault, message] of [
  ['missing cursor', {missingCursor: true}, /comments_read_cursor_missing/],
  ['repeated page', {repeatPage: true}, /comments_read_cursor_repeated_or_unfinished/],
  ['unfinished page', {unfinished: true}, /comments_read_cursor_repeated_or_unfinished/],
  ['foreign receipt', {foreignComment: true}, /comments_read_page_unbound/],
  ['HTTP error', {status: 503}, /comments_read_page_failed/],
  ['truncated response', {incomplete: true}, /comments_read_page_failed/],
  ['wrong author', {wrongAuthor: true}, /missing attribution/],
  ['wrong version', {wrongVersion: true}, /missing attribution/],
  ['extra rendered comment', {extraRendered: true}, /comments_read_rendered_scope_wrong/],
  ['read-only form', {editable: true}, /comments_read_submission_control_visible/],
  ['extra page control', {keepMore: true}, /comments_read_more_visible_after_end/],
]) test(`comment browser rejects ${name} and releases its route and data`, async () => {
  const fixture = commentReadFixture(), browser = commentPage(fixture, fault);
  await assert.rejects(documentCommentsRead({page: browser.page, ...fixture.context}), message);
  assert.equal(browser.installed, false);
  assert.deepEqual(fixture.comments, []);
  assert.equal(fixture.failures[0].stage, 'primary');
});

for (const [name, fault, message] of [
  ['peer missing data', {omitPeer: 'b'}, /comments_read_peer_mismatch/],
  ['writable recipient', {access: 'comment'}, /comments_read_access_unbound/],
  ['accepted forbidden submission', {allowSubmission: true}, /comments_read_submission_allowed/],
  ['mutation behind refusal', {mutateOnDenial: true}, /comments_read_refusal_changed_state/],
  ['wrong seed author', {author: 'foreign-owner'}, /comments_read_seed_unbound/],
  ['wrong seed revision', {revision: 99}, /comments_read_seed_unbound/],
  ['incomplete readback', {unfinished: true}, /comments_read_list_incomplete/],
  ['cleanup failed', {cleanup: true}, /cleanup_failed/],
  ['cleanup false acknowledgement', {keepDeleted: true}, /comments_read_cleanup_unconfirmed/],
]) test(`comment fixture rejects ${name}`, async () => {
  const fixture = commentReadFixture(fault);
  await assert.rejects(withCommentReadFixture(fixture.context, async () => {}), message);
});

for (const committed of [false, true]) test(`failed POST is not replayed; readback reconciles committed=${committed}`, async () => {
  const fixture = commentReadFixture(committed ? {afterCommit: true} : {beforeCommit: true});
  await assert.rejects(withCommentReadFixture(fixture.context, async () => assert.fail('must not observe')), error =>
    error === fixture.transport);
  assert.equal(fixture.requests.filter(row => row.method === 'POST').length, 1);
  const deletes = fixture.requests.filter(row => row.method === 'DELETE');
  assert.deepEqual(deletes.map(row => row.body.expected_revision), committed ? [8] : []);
  assert.deepEqual(fixture.comments, []);
  assert.deepEqual(fixture.failures, [{stage: 'primary', error: fixture.transport}]);
});

test('a changed comment identity is not overwritten by cleanup', async () => {
  const fixture = commentReadFixture();
  await assert.rejects(withCommentReadFixture(fixture.context, async () => {
    fixture.comments[0].author_subject = 'another-owner';
  }), /comments_read_cleanup_unbound/);
  assert.equal(fixture.requests.filter(row => row.method === 'DELETE').length, 0);
});

test('a cleanup failure preserves the original uncertain-write error', async () => {
  const fixture = commentReadFixture({afterCommit: true, cleanup: true});
  await assert.rejects(withCommentReadFixture(fixture.context, async () => {}), error => error === fixture.transport);
  assert.deepEqual(fixture.failures.map(row => row.stage), ['primary', 'restoration']);
  assert.equal(fixture.failures[1].error.message, 'cleanup_failed');
  assert.equal(fixture.requests.filter(row => row.method === 'POST').length, 1);
});

for (const [browserFails, databaseFails] of [[true, false], [false, false], [true, true], [false, true]]) {
  test(`route cleanup preserves primary and database failures: browser=${browserFails}, database=${databaseFails}`, async () => {
    const fixture = commentReadFixture({cleanup: databaseFails});
    const browser = commentPage(fixture, browserFails ? {status: 503} : {});
    const unroute = browser.page.unroute;
    const routeError = new Error('route_cleanup_failed');
    browser.page.unroute = async (...args) => { await unroute(...args); throw routeError; };
    await assert.rejects(documentCommentsRead({page: browser.page, ...fixture.context}), error =>
      browserFails ? error.message === 'comments_read_page_failed' : error === routeError);
    assert.equal(browser.installed, false);
    assert.ok(fixture.failures.some(row => row.stage === 'restoration' && row.error === routeError));
    assert.ok(fixture.failures.some(row => row.stage === 'primary'
      && (browserFails ? row.error.message === 'comments_read_page_failed' : row.error === routeError)));
    assert.equal(fixture.failures.filter(row => row.stage === 'primary').length, 1);
    assert.equal(fixture.failures.some(row => row.stage === 'restoration' && row.error.message === 'cleanup_failed'),
      databaseFails);
    assert.equal(fixture.requests.some(row => row.method === 'DELETE'), true);
    if (!databaseFails) assert.deepEqual(fixture.comments, []);
  });
}
