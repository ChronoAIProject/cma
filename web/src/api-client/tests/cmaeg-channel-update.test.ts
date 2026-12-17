// @vitest-environment node
import { readFileSync } from 'node:fs';
import { expect, it, vi } from 'vitest';
import { Cmaeg } from '../index.js';
import { ChannelUpdateRequestSchema } from '../cmaeg/types.js';

const examples = JSON.parse(
  readFileSync(
    new URL('../../../../api/crates/cmaeg/tests/fixtures/sdk-contract.json', import.meta.url),
    'utf8',
  ),
) as Record<string, unknown[]>;
const sample = (name: string) => examples[name]?.[0];
const json = (value: unknown) =>
  new Response(JSON.stringify(value), { headers: { 'content-type': 'application/json' } });

it('sends the same channel update key and body on retry and accepts legacy calls', async () => {
  const fetch = vi
    .fn<typeof globalThis.fetch>()
    .mockImplementation(async () => json(sample('ChannelResponse')));
  const client = new Cmaeg({ baseUrl: 'https://gateway.example', fetch });
  const update = ChannelUpdateRequestSchema(sample('ChannelUpdateRequest'));
  const options = { idempotencyKey: 'same-update' };
  await client.updateChannel('channel', update, options);
  await client.updateChannel('channel', update, options);
  await client.updateChannel('channel', update);
  expect(fetch.mock.calls.map(([, request]) => request?.body)).toEqual(
    Array(3).fill(JSON.stringify(update)),
  );
  expect(
    fetch.mock.calls.map(([, request]) => new Headers(request?.headers).get('idempotency-key')),
  ).toEqual(['same-update', 'same-update', null]);
  expect(() => client.updateChannel('channel', update, { idempotencyKey: '' })).toThrow(
    'idempotencyKey',
  );
});
