// @vitest-environment node
import { expect, it } from 'vitest';
import { ProtocolError, ValidationError } from '../index.js';
import { transport } from './resource-fixtures.js';

const owner = 'New team/A';
const quota = {
  owner_id: owner,
  revision: 4,
  default_limit: 10,
  override_limit: 9,
  effective_limit: 5,
};
const request = {
  actor: owner,
  id: 'sample-request',
  at: '2026-04-05T12:00:00Z',
  action: 'read',
  method: 'GET',
  route: '/api/v1/agents/{id}/history',
  outcome: { status: 'succeeded' },
};

it('looks up an exact owner in the body and preserves the effective platform cap', async () => {
  const t = transport();
  t.answer(quota);
  expect(await t.client.admin.readOwnerSandboxQuota(owner)).toEqual(quota);
  const call = t.calls[0]!;
  expect(new URL(call.url).pathname).toBe('/api/v1/admin/settings/sandbox-quotas/lookup');
  expect(new URL(call.url).search).toBe('');
  expect(call.init).toMatchObject({ method: 'POST', cache: 'no-store' });
  expect(JSON.parse(String(call.init.body))).toEqual({ owner_id: owner });
});

it.each([null, 0, 65_535])('sends an explicit %s limit exactly once', async (limit) => {
  const t = transport();
  const body = { owner_id: owner, limit, expected_revision: 4 };
  const result = { ...quota, revision: 5, override_limit: limit, effective_limit: 0 };
  t.answer(result);
  expect(await t.client.admin.changeOwnerSandboxQuota(body)).toEqual(result);
  expect(t.calls).toHaveLength(1);
  const call = t.calls[0]!;
  expect(new URL(call.url).pathname).toBe('/api/v1/admin/settings/sandbox-quotas');
  expect(call.init.method).toBe('PUT');
  expect(JSON.parse(String(call.init.body))).toEqual(body);
});

it('rejects malformed limits, exact owner names and missing resets before sending', () => {
  const t = transport();
  for (const value of ['', ' two', 'two ', 'a\nb', 'x'.repeat(257), '张'.repeat(86)]) {
    expect(() => t.client.admin.readOwnerSandboxQuota(value)).toThrow(ValidationError);
  }
  for (const limit of [-1, 65_536, 0.5, undefined]) {
    expect(() =>
      t.client.admin.changeOwnerSandboxQuota({
        owner_id: owner,
        expected_revision: 4,
        limit: limit as number,
      }),
    ).toThrow(ValidationError);
  }
  expect(t.calls).toHaveLength(0);
});

it('requires a matching owner, limit and incremented revision on a write receipt', async () => {
  const t = transport();
  for (const mismatch of [{ owner_id: 'other' }, { override_limit: null }, { revision: 8 }]) {
    t.answer({ ...quota, ...mismatch });
    await expect(
      t.client.admin.changeOwnerSandboxQuota({
        owner_id: owner,
        expected_revision: 3,
        limit: 9,
      }),
    ).rejects.toThrow(ProtocolError);
  }
  t.answer({ ...quota, override_limit: null, effective_limit: 15 });
  await expect(t.client.admin.readOwnerSandboxQuota(owner)).rejects.toThrow(ProtocolError);
});

it('selects the request view with an exact actor and projects away extra audit data', async () => {
  const t = transport();
  t.answer({ items: [{ ...request, detail: { internal: 'sample' } }], next: null });
  expect(await t.client.admin.listOwnerRequests(owner, { limit: 10, cursor: 'page+' })).toEqual({
    items: [request],
    next: null,
  });
  const call = t.calls[0]!;
  const url = new URL(call.url);
  expect(url.pathname).toBe('/api/v1/admin/activity');
  expect(Object.fromEntries(url.searchParams)).toEqual({
    actor: owner,
    view: 'requests',
    limit: '10',
    cursor: 'page+',
  });
  expect(call.init.cache).toBe('no-store');
});

it('refuses cross-owner activity, oversized pages and repeated cursors', async () => {
  const t = transport();
  expect(() => t.client.admin.listOwnerRequests('')).toThrow(ValidationError);
  for (const page of [
    { items: [{ ...request, actor: 'other' }], next: null },
    { items: [request, request], next: null },
    { items: [request], next: 'again' },
  ]) {
    t.answer(page);
    await expect(
      t.client.admin.listOwnerRequests(owner, { limit: 1, cursor: 'again' }),
    ).rejects.toThrow(ProtocolError);
  }
});
