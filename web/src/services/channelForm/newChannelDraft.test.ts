import { expect, it } from 'vitest';
import { clearPersistedOnSignOut } from '../../state/persisted';
import {
  clearNewChannelDraft,
  newChannelDraftKey,
  readNewChannelDraft,
  releaseNewChannelDraft,
  setNewChannelDraftOpen,
  writeNewChannelDraft,
} from './newChannelDraft';

const record = 'aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa';
const fields = {
  name: 'Synthetic draft',
  sources: [{ type: 'telegram' }],
  secrets: { telegram_bot_token: 'omitted token' },
  profile: {
    environment: { workspace: 'omitted environment' },
    context: { mcp_servers: [{ url: 'omitted server' }], system_prompt: 'kept prompt' },
  },
};

it('migrates the older draft for its owner with the create record and private fields redacted', () => {
  sessionStorage.setItem(
    newChannelDraftKey,
    JSON.stringify({ owner: 'original', fields, open: true, record }),
  );
  expect(readNewChannelDraft('other')).toBeUndefined();
  expect(readNewChannelDraft('original')).toMatchObject({
    fields: {
      name: fields.name,
      profile: { context: { system_prompt: 'kept prompt', mcp_servers: [] } },
    },
    open: true,
    record,
  });
  const current = sessionStorage.getItem('cma:channel-draft:user:original');
  expect(current).toContain('kept prompt');
  expect(current).not.toContain('omitted');
  expect(sessionStorage.getItem(newChannelDraftKey)).toContain('Synthetic draft');

  clearNewChannelDraft('original');
  expect(readNewChannelDraft('original')?.record).toBe(record);
  setNewChannelDraftOpen('original', false);
  expect(sessionStorage.getItem(newChannelDraftKey)).toBeNull();
  expect(readNewChannelDraft('original')).toMatchObject({ record, open: false });
  releaseNewChannelDraft('original', record);
  clearNewChannelDraft('original');
  expect(readNewChannelDraft('original')).toBeUndefined();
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
