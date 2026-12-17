import { afterEach, describe, expect, it, vi } from 'vitest';
import { createClient } from '@cma/client';
import { documentsClient } from './documents';
import { newDocumentShareToken } from '../documents';

const id = `doc_${'a'.repeat(32)}`;
const view = {
  id,
  owner_subject: 'owner',
  title: 'A document',
  revision: 3,
  source_revision: 2,
  sha256: 'b'.repeat(64),
  size_bytes: 8,
  created_at: '2026-10-22T00:00:00Z',
  updated_at: '2026-10-22T01:00:00Z',
  origin_agent_id: null,
  access: 'owner',
};
const client = () => documentsClient(createClient().documents);
afterEach(() => vi.unstubAllGlobals());
function response(body: unknown, status = 200) {
  const fetcher = vi.fn(
    async () =>
      new Response(JSON.stringify(body), {
        status,
        headers: { 'Content-Type': 'application/json' },
      }),
  );
  vi.stubGlobal('fetch', fetcher);
  return fetcher;
}
describe('Personal documents public transport', () => {
  it('uses account-scoped quota and rejects a partial ready snapshot', async () => {
    const api = documentsClient(createClient({ baseUrl: 'https://example.invalid' }).documents);
    const snapshot = {
      state: 'ready',
      max_document_bytes: 1048576,
      deletion_available: true,
      document_count: { used: 2, limit: 2 },
      retained_bytes: { used: 9, limit: 20 },
      retained_objects: { used: 2, limit: 10 },
      reclaim_state: 'pending',
    };
    const fetcher = response(snapshot);
    await expect(api.quota!({ deletedDocumentId: id })).resolves.toEqual(snapshot);
    expect(fetcher.mock.calls[0]).toEqual([
      `https://example.invalid/api/v1/documents/quota?deleted_document_id=${id}`,
      expect.objectContaining({ cache: 'no-store' }),
    ]);
    response({ ...snapshot, retained_bytes: undefined });
    await expect(api.quota!()).rejects.toThrow('retained_bytes');
  });

  it('preserves known additive quota reasons and ignores unknown extensions', async () => {
    response(
      {
        code: 'document_capacity',
        detail: 'Document capacity reached',
        limit_reasons: ['retained_bytes', 'new_reason'],
      },
      429,
    );
    await expect(
      client().update(
        id,
        { expected_revision: 3, markdown: 'Draft' },
        {
          idempotencyKey: 'save',
        },
      ),
    ).rejects.toMatchObject({ code: 'document_capacity', limitReasons: ['retained_bytes'] });
  });
  it('reads only bounded public recipient identities and preserves exact subjects', async () => {
    const api = () =>
      documentsClient(createClient({ baseUrl: 'https://example.invalid' }).documents);
    response([{ subject: 'Person-A', display_name: 'Example Person', avatar_url: 'omit' }]);
    await expect(api().shareRecipients(id, 'example')).resolves.toEqual([
      { subject: 'Person-A', display_name: 'Example Person' },
    ]);
    response([{ subject: ' Person-A', display_name: null }]);
    await expect(api().shareRecipients(id, 'example')).rejects.toThrow('recipient subject');
    response(Array.from({ length: 21 }, () => ({ subject: 'Person-A', display_name: null })));
    await expect(api().shareRecipients(id, 'example')).rejects.toThrow('recipient results');
  });

  it('keeps share authority in its header and refuses redirect forwarding', async () => {
    const fetcher = response({ ...view, access: 'read' });
    const token = newDocumentShareToken();
    expect(token).toMatch(/^[a-f0-9]{64}$/);
    await client().read(id, { shareToken: token });
    const [url, options] = fetcher.mock.calls[0] as unknown as [string, RequestInit];
    expect(url).toBe(`/api/v1/documents/${id}`);
    expect(url).not.toContain(token);
    expect(options).toMatchObject({
      cache: 'no-store',
      credentials: 'same-origin',
      redirect: 'error',
      referrerPolicy: 'no-referrer',
    });
    expect(new Headers(options.headers).get('X-CMA-Document-Share-Token')).toBe(token);
  });
  it('preserves the exact mutation key and revision without automatic conflict retries', async () => {
    const fetcher = response(
      { code: 'document_revision_conflict', detail: 'Document revision changed' },
      409,
    );
    await expect(
      client().update(
        id,
        { expected_revision: 3, markdown: '# Edited' },
        { idempotencyKey: 'stable-save' },
      ),
    ).rejects.toMatchObject({ status: 409, code: 'document_revision_conflict' });
    expect(fetcher).toHaveBeenCalledTimes(1);
    const options = (fetcher.mock.calls[0] as unknown as [string, RequestInit])[1];
    expect(new Headers(options.headers).get('Idempotency-Key')).toBe('stable-save');
    expect(JSON.parse(String(options.body))).toEqual({
      expected_revision: 3,
      markdown: '# Edited',
    });
  });
  it('binds deletion to the exact document, revision and recorded receipt', async () => {
    const receipt = { id, revision: 4, deleted_at: view.updated_at };
    const fetcher = response(receipt);
    await expect(client().delete(id, 3, { idempotencyKey: 'one-delete' })).resolves.toEqual(
      receipt,
    );
    expect(fetcher).toHaveBeenCalledWith(
      `/api/v1/documents/${id}`,
      expect.objectContaining({
        method: 'DELETE',
        headers: expect.objectContaining({ 'idempotency-key': 'one-delete' }),
        body: JSON.stringify({ expected_revision: 3 }),
      }),
    );
    for (const bad of [
      { ...receipt, id: 'another' },
      { ...receipt, revision: 5 },
      { ...receipt, deleted_at: 'invalid' },
    ]) {
      response(bad);
      await expect(client().delete(id, 3, { idempotencyKey: 'one-delete' })).rejects.toThrow(
        'did not confirm',
      );
    }
    response({ code: 'document_unavailable', detail: 'Document unavailable' }, 503);
    await expect(client().delete(id, 3, { idempotencyKey: 'one-delete' })).rejects.toMatchObject({
      status: 503,
    });
  });

  it('refuses mismatched revocation receipts and preserves confirmed server refusals', async () => {
    for (const call of [
      () => client().revoke(id, 'recipient', 3, { idempotencyKey: 'one-revoke' }),
      () => client().revokeLink(id, 'link', 3, { idempotencyKey: 'one-revoke' }),
    ]) {
      response({ ...view, revision: 4 });
      await expect(call()).resolves.toMatchObject({ id, revision: 4 });
      for (const bad of [
        { ...view, revision: 3 },
        { ...view, id: `doc_${'f'.repeat(32)}`, revision: 4 },
        { ...view, revision: 4, access: 'read' },
      ]) {
        response(bad);
        await expect(call()).rejects.toThrow('invalid document revocation receipt');
      }
      response({ code: 'document_not_found', detail: 'Document missing' }, 404);
      await expect(call()).rejects.toMatchObject({ status: 404 });
    }
  });
  it('keeps document metadata revision separate from source revision', async () => {
    response(view);
    await expect(client().read(id)).resolves.toMatchObject({
      revision: 3,
      source_revision: 2,
    });
    response({ id, revision: 2, markdown: '# source' });
    await expect(client().source(id, { revision: 2 })).resolves.toMatchObject({
      revision: 2,
    });
    response({ id, revision: 3, markdown: '# source' });
    await expect(client().source(id, { revision: 2 })).rejects.toThrow('invalid document source');
  });
  it('refuses mismatched identities, oversized sources and invalid listing receipts', async () => {
    response({ ...view, id: `doc_${'c'.repeat(32)}` });
    await expect(client().read(id)).rejects.toThrow('identity mismatch');
    response({ id, revision: 2, markdown: '界'.repeat(350000) });
    await expect(client().source(id)).rejects.toThrow('invalid document source');
    response({ items: [view], next: 4 });
    await expect(client().list()).rejects.toThrow('next: expected a string');
  });
  it('sends source mutations and comments through the same public API', async () => {
    const fetcher = response(
      {
        document: view,
        comment: {
          id: 'comment',
          author_subject: 'owner',
          body: 'Review',
          document_revision: 2,
          created_at: view.created_at,
        },
      },
      201,
    );
    await client().comment(
      id,
      { body: 'Review', document_revision: 2 },
      { idempotencyKey: 'one-comment', shareToken: 'd'.repeat(64) },
    );
    expect(fetcher).toHaveBeenCalledWith(
      `/api/v1/documents/${id}/comments`,
      expect.objectContaining({
        method: 'POST',
        redirect: 'error',
        body: JSON.stringify({ body: 'Review', document_revision: 2 }),
      }),
    );
    const [, init] = fetcher.mock.calls[0] as unknown as [string, RequestInit];
    expect(new Headers(init.headers).get('X-CMA-Document-Share-Token')).toBe('d'.repeat(64));
  });
});
