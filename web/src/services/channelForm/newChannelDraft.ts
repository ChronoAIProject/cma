import {
  channelDraftStorageKey,
  clearChannelRecord,
  openChannelDraft,
  readChannelRecord,
} from '../../state/channels';
import { newChannelDraft, object, without, type Fields } from './model';

import { persistableJson } from '../studio/contracts/fields';

export const newChannelDraftKey = 'cma:event-gateway:new-channel:v1';
const recordId = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/;
const draftKeys = [
  'schema_version',
  'name',
  'provider',
  'profile',
  'sources',
  'partition',
  'reply',
  'connection_ref',
  'connection_admission',
];

export interface NewChannelDraft {
  readonly fields: Fields;
  readonly open: boolean;
  readonly privateFields: boolean;
  readonly record?: string;
}

function hasPrivateProfile(fields: Fields) {
  const profile = object(fields.profile);
  const servers = object(profile.context).mcp_servers;
  return profile.environment != null || (Array.isArray(servers) && servers.length > 0);
}

function draftSettings(fields: Fields): Fields {
  const profile = object(fields.profile);
  return object(
    persistableJson({
      ...Object.fromEntries(
        draftKeys.filter((key) => Object.hasOwn(fields, key)).map((key) => [key, fields[key]]),
      ),
      profile: {
        ...without(profile, ['environment']),
        context: { ...without(object(profile.context), ['mcp_servers']), mcp_servers: [] },
      },
    }),
  );
}

export function parseNewChannelDraft(owner: string, raw: string): NewChannelDraft | undefined {
  if (!owner) return;
  const saved = object(JSON.parse(raw));
  return saved.owner === owner ? decodeDraft(owner, saved) : undefined;
}

function decodeDraft(owner: string, value: unknown): NewChannelDraft | undefined {
  const saved = object(value);
  const fields = object(saved.fields);
  if (typeof fields.name !== 'string' || !Array.isArray(fields.sources)) return;
  const initial = newChannelDraft(owner);
  const restored = draftSettings(fields);
  const profile = object(initial.profile);
  const savedProfile = object(restored.profile);
  const savedReply = object(restored.reply);
  // JSON stores a cleared number field as null. Restore the invalid input value.
  if (savedReply.ack_after_ms === null) restored.reply = { ...savedReply, ack_after_ms: NaN };
  return {
    fields: {
      ...initial,
      ...restored,
      profile: {
        ...profile,
        ...savedProfile,
        model: { ...object(profile.model), ...object(savedProfile.model) },
        context: { ...object(profile.context), ...object(savedProfile.context) },
      },
    },
    open: saved.open === true,
    privateFields: saved.privateFields === true || hasPrivateProfile(fields),
    record:
      typeof saved.record === 'string' && recordId.test(saved.record) ? saved.record : undefined,
  };
}

function accessDraft(
  owner: string,
  visit: (draft: NewChannelDraft | null, save: (next: NewChannelDraft | null) => void) => void,
) {
  if (!owner) return;
  const store = openChannelDraft(
    owner,
    newChannelDraftKey,
    (value) => decodeDraft(owner, value),
    (raw) => parseNewChannelDraft(owner, raw),
  );
  try {
    const { draft, save } = store.getState();
    visit(draft, (next) => {
      save(next);
      // Older clients still need their recovery copy during the compatibility
      // release. A durable tombstone prevents reimport if removal fails.
      if (next !== null || !store.isDurable()) return;
      const raw = readChannelRecord(newChannelDraftKey);
      const legacy = raw === null ? undefined : parseNewChannelDraft(owner, raw);
      if (legacy && (!draft?.record || !legacy.record || legacy.record === draft.record))
        clearChannelRecord(newChannelDraftKey);
    });
  } catch {
    console.warn('Could not finish updating the saved channel draft.');
  } finally {
    store.close();
  }
}

export function readNewChannelDraft(owner: string): NewChannelDraft | undefined {
  if (!owner) return;
  try {
    if (readChannelRecord(channelDraftStorageKey(owner)) === null) {
      const raw = readChannelRecord(newChannelDraftKey);
      if (raw === null || !parseNewChannelDraft(owner, raw)) return;
    }
    let restored: NewChannelDraft | undefined;
    accessDraft(owner, (draft) => {
      restored = draft ?? undefined;
    });
    return restored;
  } catch {
    console.warn('Could not restore the saved channel draft.');
  }
}

export function writeNewChannelDraft(
  owner: string,
  fields: Fields,
  privateFields: boolean,
  record?: string,
) {
  accessDraft(owner, (_draft, save) => {
    save({
      fields: draftSettings(fields),
      open: true,
      privateFields: privateFields || hasPrivateProfile(fields),
      record,
    });
  });
}

export function setNewChannelDraftOpen(owner: string, open: boolean) {
  accessDraft(owner, (draft, save) => {
    if (draft) save({ ...draft, open });
  });
}

export function clearNewChannelDraft(owner?: string, record?: string) {
  if (!owner) {
    try {
      clearChannelRecord(newChannelDraftKey);
    } catch {
      console.warn('Could not remove the older channel draft during sign-out.');
    }
    return;
  }
  accessDraft(owner, (draft, save) => {
    if (draft && draft.record === record) save(null);
  });
}

export function releaseNewChannelDraft(owner: string, record: string) {
  accessDraft(owner, (draft, save) => {
    if (draft?.record === record) save({ ...draft, record: undefined });
  });
}
