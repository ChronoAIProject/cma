// @vitest-environment node
import { readFileSync } from 'node:fs';
import { expect, it, vi } from 'vitest';
import { Cmaeg } from '../index.js';

const examples = JSON.parse(
  readFileSync(
    new URL('../../../../api/crates/cmaeg/tests/fixtures/sdk-contract.json', import.meta.url),
    'utf8',
  ),
) as Record<string, unknown[]>;
const json = (value: unknown, status = 200) =>
  new Response(JSON.stringify(value), { status, headers: { 'content-type': 'application/json' } });

it('returns an empty native thread scan page without automatically fetching its continuation', async () => {
  const expected = examples.ConversationHistoryPage?.[2];
  const fetch = vi.fn<typeof globalThis.fetch>().mockResolvedValueOnce(json(expected));
  const client = new Cmaeg({ baseUrl: 'https://gateway.example', fetch });
  const page = await client.readEventHistory('original');
  expect(page).toEqual(expected);
  expect(page.messages).toEqual([]);
  expect(page.scanned_messages).toBe(25);
  expect(page.continuation.status).toBe('more_visible_rows');
  expect(fetch).toHaveBeenCalledOnce();
  expect(fetch.mock.calls[0]?.[0]).toBe('https://gateway.example/v1/events/original/history');
});

it('preserves native mixed post text and media omission without fetching media or continuation', async () => {
  const expected = examples.ConversationHistoryPage?.[3];
  const fetch = vi.fn<typeof globalThis.fetch>().mockResolvedValueOnce(json(expected));
  const client = new Cmaeg({ baseUrl: 'https://gateway.example', fetch });
  const page = await client.readEventHistory('original', undefined, { includeMedia: true });
  expect(page).toEqual(expected);
  expect(page.messages[0]?.text).toBe('Earlier postText before and after omitted media');
  expect(page.messages[0]?.omitted_content).toEqual(['media']);
  expect(page.messages[0]?.attachments).toEqual([]);
  expect(fetch).toHaveBeenCalledOnce();
  expect(fetch.mock.calls[0]?.[0]).toBe(
    'https://gateway.example/v1/events/original/history?include_media=true',
  );
});

it('pins explicit mixed-history opt-in to each opaque cursor request without changing legacy calls', async () => {
  const fetch = vi
    .fn<typeof globalThis.fetch>()
    .mockImplementation(async () => json(examples.ConversationHistoryPage?.[0]));
  const client = new Cmaeg({ baseUrl: 'https://gateway.example', fetch });
  await client.readEventHistory('original', 'opaque/+?cursor', { includeMedia: true });
  await client.readEventHistory('original', 'opaque/+?cursor', { includeMedia: false });
  expect(fetch.mock.calls.map((call) => call[0])).toEqual([
    'https://gateway.example/v1/events/original/history?cursor=opaque%2F%2B%3Fcursor&include_media=true',
    'https://gateway.example/v1/events/original/history?cursor=opaque%2F%2B%3Fcursor',
  ]);
});
