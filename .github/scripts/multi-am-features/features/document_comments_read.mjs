import {randomUUID} from 'node:crypto';
import {isDeepStrictEqual as equal} from 'node:util';
import {check, id, other} from '../cma/core.mjs';
import {withRestoration} from '../failure.mjs';

// The enclosing browse journey owns this disposable document and its read grant.
// Keep seed/cleanup requests separate from browser observations and never retry a
// failed POST: an unknown outcome is reconciled by its unique text and readback.
export async function withCommentReadFixture({owner, reader, ingress, documentId, recordFailure}, observe) {
  check(id(documentId) && ['a', 'b'].includes(ingress), 'comments_read_fixture_invalid');
  const peer = other(ingress), path = '/api/v1/documents/' + documentId;
  const endpoint = path + '/comments';
  const document = (await owner.request(peer, 'GET', path)).body;
  check(document.id === documentId && document.access === 'owner' && id(document.owner_subject)
    && Number.isSafeInteger(document.source_revision), 'comments_read_document_unbound');
  const read = async (client, am) => {
    const {body} = await client.request(am, 'GET', endpoint);
    check(Array.isArray(body?.items) && body.next === null, 'comments_read_list_incomplete');
    return body.items;
  };
  check((await read(owner, peer)).length === 0, 'comments_read_fixture_not_empty');
  const texts = [0, 1].map(index => `Read fixture ${randomUUID()} ${index}`);
  const receipts = [];
  const bound = comment => id(comment?.id) && texts.includes(comment.body)
    && comment.author_subject === document.owner_subject
    && comment.document_revision === document.source_revision;
  const ordered = rows => [...rows].sort((a, b) => a.id.localeCompare(b.id));
  await withRestoration(async () => {
    for (const body of texts) {
      const {body: added} = await owner.request(peer, 'POST', endpoint, {key: randomUUID(),
        body: {body, document_revision: document.source_revision}, allowed: [201]});
      check(bound(added?.comment) && added.comment.body === body
        && !receipts.some(row => row.id === added.comment.id), 'comments_read_seed_unbound');
      receipts.push(added.comment);
    }
    for (const am of [ingress, peer]) {
      const {body: visible} = await reader.request(am, 'GET', path);
      check(visible.id === documentId && visible.access === 'read'
        && visible.source_revision === document.source_revision, 'comments_read_access_unbound');
      check(equal(ordered(await read(reader, am)), ordered(receipts)), 'comments_read_peer_mismatch');
      const denied = await reader.request(am, 'POST', endpoint, {key: randomUUID(),
        body: {body: 'Read-only submission must fail', document_revision: document.source_revision}, allowed: [404]});
      check(denied.status === 404, 'comments_read_submission_allowed');
      check(equal(ordered(await read(owner, am)), ordered(receipts)), 'comments_read_refusal_changed_state');
    }
    await observe({document, comments: receipts});
  }, async () => {
    const found = (await read(owner, peer)).filter(row => texts.includes(row.body));
    check(found.every(bound) && new Set(found.map(row => row.body)).size === found.length
      && found.every(row => !receipts.some(receipt => receipt.body === row.body && !equal(receipt, row))),
    'comments_read_cleanup_unbound');
    for (const comment of found) {
      const {body: current} = await owner.request(peer, 'GET', path);
      check(current.id === documentId && current.access === 'owner' && Number.isSafeInteger(current.revision),
        'comments_read_cleanup_revision_missing');
      await owner.request(peer, 'DELETE', endpoint + '/' + comment.id,
        {key: randomUUID(), body: {expected_revision: current.revision}});
    }
    for (const am of [ingress, peer]) {
      check(!(await read(owner, am)).some(row => texts.includes(row.body)), 'comments_read_cleanup_unconfirmed');
    }
  }, recordFailure);
}

export async function documentCommentsRead({page, ...context}) {
  const timeout = 15000;
  const recordedPrimary = new Set();
  const recordFailure = async (stage, error) => {
    // Both restoration scopes see the same primary; retain it once while
    // keeping route and database restoration failures independently visible.
    if (stage === 'primary' && recordedPrimary.has(error)) return;
    await context.recordFailure?.(stage, error);
    if (stage === 'primary') recordedPrimary.add(error);
  };
  await withCommentReadFixture({...context, recordFailure}, async ({document, comments}) => {
    const endpoint = '/api/v1/documents/' + document.id + '/comments';
    const origin = new URL(page.url()).origin;
    const matches = url => url.origin === origin && url.pathname === endpoint;
    // Change only page size; both pages and the opaque cursor come from the AM.
    const onePerPage = route => {
      if (route.request().method() !== 'GET') return route.fallback();
      const url = new URL(route.request().url());
      url.searchParams.set('limit', '1');
      return route.continue({url: url.href});
    };
    const panel = page.getByRole('complementary', {name: 'Document comments', exact: true});
    const more = panel.getByRole('button', {name: 'More comments', exact: true});
    const observe = async (action, cursor = null) => {
      const [response] = await Promise.all([
        page.waitForResponse(response => matches(new URL(response.url()))
          && response.request().method() === 'GET'
          && new URL(response.url()).searchParams.get('cursor') === cursor, {timeout}), action(),
      ]);
      check(response.status() === 200 && await response.finished() === null, 'comments_read_page_failed');
      const body = await response.json();
      check(body.items?.length === 1 && comments.some(row => equal(row, body.items[0])),
        'comments_read_page_unbound');
      return body;
    };
    const rendered = async expected => {
      for (const comment of expected) {
        const article = panel.getByRole('article').filter({hasText: comment.body});
        await article.getByText(comment.body, {exact: true}).waitFor({timeout});
        await article.getByText(comment.author_subject, {exact: true}).waitFor({timeout});
        await article.getByText('Version ' + comment.document_revision, {exact: true}).waitFor({timeout});
      }
      check(await panel.getByRole('article').count() === expected.length, 'comments_read_rendered_scope_wrong');
      await panel.getByText('You have view access to this document.', {exact: true}).waitFor({timeout});
      check(await panel.getByRole('textbox', {name: 'Add a comment', exact: true}).count() === 0
        && await panel.getByRole('button', {name: 'Comment', exact: true}).count() === 0,
      'comments_read_submission_control_visible');
    };
    await page.route(matches, onePerPage);
    await withRestoration(async () => {
      const first = await observe(() => page.getByRole('button', {name: 'Comments', exact: true}).click({timeout}));
      check(typeof first.next === 'string' && first.next.length > 0, 'comments_read_cursor_missing');
      await rendered(first.items);
      const second = await observe(() => more.click({timeout}), first.next);
      check(second.next === null && first.items[0].id !== second.items[0].id,
        'comments_read_cursor_repeated_or_unfinished');
      await rendered(comments);
      check(await more.count() === 0, 'comments_read_more_visible_after_end');
    }, () => page.unroute(matches, onePerPage), recordFailure);
  });
}
