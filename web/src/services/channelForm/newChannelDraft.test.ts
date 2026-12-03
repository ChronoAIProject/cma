import { expect, it, vi } from 'vitest';
import { channelDraftStorageKey } from '../../state/channels';
import { clearPersistedOnSignOut } from '../../state/persisted';
import {
  clearNewChannelDraft,
  newChannelDraftKey,
  parseNewChannelDraft,
  readNewChannelDraft,
  releaseNewChannelDraft,
  setNewChannelDraftOpen,
  writeNewChannelDraft,
} from './newChannelDraft';

const record = 'aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa';
const otherRecord = 'bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb';
const fields = {
  name: 'Synthetic draft',
  sources: [{ type: 'telegram' }],
  secrets: { telegram_bot_token: 'omitted token' },
  profile: {
    environment: { workspace: 'omitted environment' },
    context: { mcp_servers: [{ url: 'omitted server' }], system_prompt: 'kept prompt' },
  },
};

function seedLegacy(owner = 'original', pendingRecord = record) {
  const raw = JSON.stringify({ owner, fields, open: true, record: pendingRecord });
  sessionStorage.setItem(newChannelDraftKey, raw);
  return raw;
}

it('preserves the older create record across migration, edits, close and release', () => {
  const legacy = seedLegacy();
  expect(readNewChannelDraft('other')).toBeUndefined();
  expect(readNewChannelDraft('original')).toMatchObject({
    fields: {
      name: fields.name,
      profile: { context: { system_prompt: 'kept prompt', mcp_servers: [] } },
    },
    open: true,
    record,
  });
  const current = sessionStorage.getItem(channelDraftStorageKey('original'));
  expect(current).toContain('kept prompt');
  expect(current).not.toContain('omitted');
  expect(sessionStorage.getItem(newChannelDraftKey)).toContain('Synthetic draft');

  clearNewChannelDraft('original');
  expect(readNewChannelDraft('original')?.record).toBe(record);
  writeNewChannelDraft('original', { ...fields, name: 'Edited' }, false, record);
  setNewChannelDraftOpen('original', false);
  expect(sessionStorage.getItem(newChannelDraftKey)).toBe(legacy);
  expect(parseNewChannelDraft('original', legacy)?.record).toBe(record);
  expect(readNewChannelDraft('original')).toMatchObject({
    fields: { name: 'Edited' },
    record,
    open: false,
  });
  releaseNewChannelDraft('original', record);
  expect(readNewChannelDraft('original')?.record).toBeUndefined();
  expect(sessionStorage.getItem(newChannelDraftKey)).toBe(legacy);
  clearNewChannelDraft('original');
  expect(sessionStorage.getItem(newChannelDraftKey)).toBeNull();
  expect(readNewChannelDraft('original')).toBeUndefined();
});

it('keeps a discarded scoped draft cleared when the legacy record is malformed', () => {
  writeNewChannelDraft('original', fields, false);
  sessionStorage.setItem(newChannelDraftKey, '{incomplete');
  expect(readNewChannelDraft('original')?.fields.name).toBe(fields.name);

  clearNewChannelDraft('original');

  expect(readNewChannelDraft('original')).toBeUndefined();
});

it('leaves a tombstone when legacy removal fails after confirmed creation', () => {
  const legacy = seedLegacy();
  expect(readNewChannelDraft('original')?.record).toBe(record);
  const removeItem = vi.spyOn(Storage.prototype, 'removeItem').mockImplementationOnce(() => {
    throw new DOMException('Storage denied', 'SecurityError');
  });
  try {
    clearNewChannelDraft('original', record);
    expect(removeItem).toHaveBeenCalledExactlyOnceWith(newChannelDraftKey);
  } finally {
    removeItem.mockRestore();
  }
  expect(sessionStorage.getItem(newChannelDraftKey)).toBe(legacy);
  expect(JSON.parse(sessionStorage.getItem(channelDraftStorageKey('original'))!)).toMatchObject({
    state: { draft: null },
  });
  expect(readNewChannelDraft('original')).toBeUndefined();
});

it('preserves recovery evidence when the tombstone cannot be saved', () => {
  const legacy = seedLegacy();
  expect(readNewChannelDraft('original')?.record).toBe(record);
  const setItem = vi.spyOn(Storage.prototype, 'setItem').mockImplementationOnce(() => {
    throw new DOMException('Storage full', 'QuotaExceededError');
  });
  try {
    clearNewChannelDraft('original', record);
    expect(setItem).toHaveBeenCalledTimes(1);
  } finally {
    setItem.mockRestore();
  }
  expect(sessionStorage.getItem(newChannelDraftKey)).toBe(legacy);
  expect(readNewChannelDraft('original')?.record).toBe(record);
});

it.each([
  { owner: 'other', record },
  { owner: 'original', record: otherRecord },
])('leaves a different legacy create intact when clearing the current record (%j)', (legacy) => {
  writeNewChannelDraft('original', fields, false, record);
  const raw = seedLegacy(legacy.owner, legacy.record);
  clearNewChannelDraft('original', otherRecord);
  expect(readNewChannelDraft('original')?.record).toBe(record);
  clearNewChannelDraft('original', record);
  expect(readNewChannelDraft('original')).toBeUndefined();
  expect(sessionStorage.getItem(newChannelDraftKey)).toBe(raw);
});

it('keeps accounts isolated and clears draft snapshots on sign-out', () => {
  writeNewChannelDraft('original', fields, false);
  writeNewChannelDraft('other', { ...fields, name: 'Other account' }, false);
  expect(readNewChannelDraft('original')).toMatchObject({
    fields: { name: fields.name },
    privateFields: true,
  });
  expect(readNewChannelDraft('other')?.fields.name).toBe('Other account');
  clearPersistedOnSignOut();
  expect(readNewChannelDraft('original')).toBeUndefined();
  expect(readNewChannelDraft('other')).toBeUndefined();
});
