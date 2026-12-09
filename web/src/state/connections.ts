import {
  connectionUrl,
  type ActiveConnection,
  type StartedConnection,
} from '../connections/client';
import { firstOpen, persisted, tabStorage } from './persisted';

export interface PendingConnectionIntent extends ActiveConnection {
  readonly force: boolean;
  readonly started?: StartedConnection;
}

export interface ConnectionIntentRecord {
  readonly owner: string;
  readonly needsResume: boolean;
  readonly pending?: PendingConnectionIntent;
}

const maxRecordLength = 16_384;

function boundedString(value: unknown, max = 512): value is string {
  return typeof value === 'string' && value.length > 0 && value.length <= max;
}

function object(value: unknown): Record<string, unknown> | undefined {
  return value !== null && typeof value === 'object'
    ? (value as Record<string, unknown>)
    : undefined;
}

function decodeHandoff(value: unknown): StartedConnection | undefined {
  const row = object(value);
  if (
    !row ||
    !boundedString(row.owner) ||
    !boundedString(row.service_id) ||
    !boundedString(row.intent_id) ||
    !boundedString(row.hosted_url, 8_192) ||
    !boundedString(row.expires_at, 64) ||
    !Number.isFinite(Date.parse(row.expires_at)) ||
    (row.user_code !== undefined && !boundedString(row.user_code))
  )
    return;
  const url = connectionUrl(row.hosted_url);
  if (!url) return;
  return {
    owner: row.owner,
    intent_id: row.intent_id,
    service_id: row.service_id,
    hosted_url: url,
    expires_at: row.expires_at,
    user_code: row.user_code,
  };
}

export function decodeConnectionIntent(
  value: unknown,
  owner: string,
): ConnectionIntentRecord | undefined {
  const row = object(value);
  if (!row || row.owner !== owner || typeof row.needsResume !== 'boolean') return;
  const record = { owner, needsResume: row.needsResume };
  if (row.pending === undefined) return record;
  const pending = object(row.pending);
  if (
    !pending ||
    !boundedString(pending.service_id) ||
    !boundedString(pending.intent_id) ||
    typeof pending.force !== 'boolean'
  )
    return;
  const started = decodeHandoff(pending.started);
  if (
    pending.started !== undefined &&
    (!started ||
      started.owner !== owner ||
      started.intent_id !== pending.intent_id ||
      started.service_id !== pending.service_id)
  )
    return;
  return {
    ...record,
    pending: {
      service_id: pending.service_id,
      intent_id: pending.intent_id,
      force: pending.force,
      started,
    },
  };
}

function parse(raw: string) {
  if (raw.length > maxRecordLength) return undefined;
  try {
    return JSON.parse(raw) as unknown;
  } catch {
    return undefined;
  }
}

interface IntentState {
  readonly record: ConnectionIntentRecord | null;
  readonly save: (record: ConnectionIntentRecord) => void;
}

function connectionIntentName(scope: string) {
  // A reversible encoding keeps even distinct target strings in distinct keys.
  const suffix = Array.from(new TextEncoder().encode(scope), (byte) =>
    byte.toString(16).padStart(2, '0'),
  ).join('');
  return `connection-intent-${suffix}`;
}

export function connectionIntentStorageKey(owner: string, scope: string) {
  return `cma:${connectionIntentName(scope)}:user:${encodeURIComponent(owner)}`;
}

export function openConnectionIntentStore(
  owner: string,
  scope: string,
  legacy?: StartedConnection,
) {
  return persisted<IntentState, Pick<IntentState, 'record'>>(
    (set) => ({ record: null, save: (record) => set({ record }) }),
    {
      name: connectionIntentName(scope),
      owner,
      version: 1,
      partialize: ({ record }) => {
        if (!record?.pending?.started) return { record };
        const { owner, intent_id, service_id, hosted_url, expires_at } = record.pending.started;
        return {
          record: {
            ...record,
            pending: {
              ...record.pending,
              started: { owner, intent_id, service_id, hosted_url, expires_at },
            },
          },
        };
      },
      decode: (saved) => ({
        record: decodeConnectionIntent(object(saved)?.record, owner) ?? null,
      }),
      migrate: (_saved, version, storage) => {
        if (version !== firstOpen) throw new Error('Unsupported connection recovery version.');
        const raw = storage.getItem(`cma.connection-recovery.v1.${scope}`);
        const record =
          raw === null
            ? legacy && {
                owner: legacy.owner,
                needsResume: true,
                pending: {
                  service_id: legacy.service_id,
                  intent_id: legacy.intent_id,
                  force: false,
                  started: legacy,
                },
              }
            : parse(raw);
        return {
          record: decodeConnectionIntent(record, owner) ?? {
            owner,
            needsResume: raw !== null || legacy !== undefined,
          },
        };
      },
    },
  );
}

export function savedConnection(
  key: string,
  includeExpired: boolean,
): StartedConnection | undefined {
  try {
    const raw = tabStorage().getItem(`cma.connection.${key}`);
    const value = raw === null ? undefined : decodeHandoff(parse(raw));
    if (value && (includeExpired || Date.parse(value.expires_at) > Date.now())) return value;
  } catch {
    console.warn('Could not read the saved connection handoff.');
  }
}

export function saveLegacyConnection(key: string, value?: StartedConnection): void {
  try {
    const storageKey = `cma.connection.${key}`;
    if (value === undefined) tabStorage().removeItem(storageKey);
    else tabStorage().setItem(storageKey, JSON.stringify(decodeHandoff(value)));
  } catch {
    console.warn('Could not update the saved connection handoff.');
  }
}
