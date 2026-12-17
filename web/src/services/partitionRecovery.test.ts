import { expect, it, vi } from 'vitest';
import { partitionResetStorageKey, writeChannelRecord } from '../state/channels';
import { clearResetIntent, readResetIntent, resetPartition } from './partitionRecovery';

const request = {
  partition_key: 'conversation',
  expected_version: 7,
  expected_agent_id: 'deleted-agent',
};

it('replays an unresolved reset from old tab storage with its original bytes and key', async () => {
  const key = partitionResetStorageKey('owner', 'record', 'channel');
  const intent = { key: 'original-reset', conversation: 'transport-conversation', request };
  sessionStorage.setItem(key, JSON.stringify(intent));
  expect(readResetIntent(partitionResetStorageKey('other', 'record', 'channel'))).toBeUndefined();
  expect(
    readResetIntent(partitionResetStorageKey('owner', 'other-record', 'channel')),
  ).toBeUndefined();

  const fetch = vi
    .spyOn(globalThis, 'fetch')
    .mockRejectedValue(new Error('connection interrupted'));
  try {
    await expect(resetPartition('channel', readResetIntent(key)!)).rejects.toThrow(
      'connection interrupted',
    );
    clearResetIntent(key, 'another-reset');
    expect(readResetIntent(key)).toEqual(intent);
    await expect(resetPartition('channel', readResetIntent(key)!)).rejects.toThrow(
      'connection interrupted',
    );
    expect(fetch.mock.calls.map(([, options]) => options)).toEqual(
      Array.from({ length: 2 }, () =>
        expect.objectContaining({
          method: 'POST',
          headers: expect.objectContaining({ 'Idempotency-Key': 'original-reset' }),
          body: JSON.stringify(request),
        }),
      ),
    );
  } finally {
    fetch.mockRestore();
  }
});

it('fails closed on a malformed reset record and preserves it', () => {
  const key = partitionResetStorageKey('owner', 'record', 'channel');
  writeChannelRecord(key, { key: '', conversation: 'transport-conversation', request });
  expect(() => readResetIntent(key)).toThrow('Invalid retained partition reset request');
  expect(() => clearResetIntent(key, 'original-reset')).toThrow();
  expect(sessionStorage.getItem(key)).not.toBeNull();
});
