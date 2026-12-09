// @vitest-environment node
import { expect, it, vi } from 'vitest';
import {
  publicationReceipt,
  revisionRequest,
} from '../../../build/fixtures/channelProfileRevision';
import { Cmaeg } from '../index';

it('scopes profile operations to the requested owner and preserves the exact publish request', async () => {
  const fetch = vi
    .fn<typeof globalThis.fetch>()
    .mockImplementation(async () => Response.json(publicationReceipt));
  const client = new Cmaeg({ baseUrl: 'https://gateway.example', fetch });
  const owner = 'fixture-organization';
  const id = 'fixture/channel';
  const root = 'https://gateway.example/v1/channels/fixture%2Fchannel/profile-revisions';
  await client.baselineChannelProfileRevisions(id, { expected_version: 3 }, { owner });
  await expect(
    client.publishChannelProfileRevision(id, revisionRequest, { owner }),
  ).resolves.toEqual(publicationReceipt);
  expect(
    fetch.mock.calls.map(([url, init]) => [url, init?.method, JSON.parse(String(init?.body))]),
  ).toEqual([
    [root + '/baseline', 'POST', { expected_version: 3 }],
    [root, 'PUT', revisionRequest],
  ]);
  for (const [, init] of fetch.mock.calls) {
    const headers = new Headers(init?.headers);
    expect(headers.get('X-CMAEG-Owner')).toBe(owner);
    expect(headers.has('Idempotency-Key')).toBe(false);
  }
});

it('validates the version locally and reports a single conflict from the service', async () => {
  const fetch = vi
    .fn<typeof globalThis.fetch>()
    .mockImplementation(async () =>
      Response.json({ status: 409, code: 'conflict', detail: 'Fixture refusal' }, { status: 409 }),
    );
  const client = new Cmaeg({ baseUrl: 'https://gateway.example', fetch });
  expect(() =>
    client.baselineChannelProfileRevisions('fixture', { expected_version: 0 }),
  ).toThrow();
  expect(fetch).not.toHaveBeenCalled();
  await expect(
    client.publishChannelProfileRevision('fixture', revisionRequest),
  ).rejects.toMatchObject({ status: 409 });
  expect(fetch).toHaveBeenCalledTimes(1);
});
