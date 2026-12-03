import {
  boolean,
  enumeration,
  integer,
  object,
  optional,
  text,
  type Output,
} from '../api-client/schema';
import { triggerContent, triggerDocument } from '../api-client/trigger-authoring/types';
import { createDraftsStore, formDraftKey } from './drafts';
import { ownedTabStorage } from './persisted';

export const newTriggerDraftScope = 'trigger:new:0';

const savePlan = object({
  content: triggerContent,
  source: object({ label: text, source_url: text }),
  action: enumeration('save', 'publish', 'add-source'),
  step: integer,
});

export type TriggerSavePlan = Output<typeof savePlan>;

const recoveryRecord = object({
  version: integer,
  key: text,
  plan: savePlan,
  progress: optional(
    object({
      document: triggerDocument,
      sourceSaved: optional(boolean),
    }),
  ),
  binding: optional(
    object({
      id: text,
      draftVersion: integer,
      step: integer,
    }),
  ),
});

export type TriggerCreateBinding = NonNullable<Output<typeof recoveryRecord>['binding']>;
export type TriggerCreateProgress = NonNullable<Output<typeof recoveryRecord>['progress']>;

function storageKey(owner: string) {
  return `cma:trigger-create:user:${encodeURIComponent(owner)}`;
}

function decode(raw: string) {
  const record = recoveryRecord(JSON.parse(raw));
  if (
    record.version !== 1 ||
    !/^[a-f\d]{8}-[a-f\d]{4}-4[a-f\d]{3}-[89ab][a-f\d]{3}-[a-f\d]{12}$/i.test(record.key) ||
    record.plan.step > 4 ||
    (record.binding !== undefined && (!record.binding.id || record.binding.step > 4))
  )
    throw new Error('Invalid Trigger creation recovery record.');
  return record;
}

function retained(owner: string, initial: string) {
  const name = storageKey(owner);
  const record = decode(initial);
  let raw = initial;
  const assertCurrent = () => {
    const storage = ownedTabStorage();
    if (storage.getItem(name) !== raw)
      throw new Error('Trigger creation recovery is no longer current.');
    return storage;
  };
  const replace = (next: Output<typeof recoveryRecord>) => {
    const storage = assertCurrent();
    const encoded = JSON.stringify(next);
    if (encoded === raw) return;
    storage.setItem(name, encoded);
    raw = encoded;
  };
  return {
    ...record,
    assertCurrent,
    checkpoint: (progress: TriggerCreateProgress) => replace({ ...record, progress }),
    settle: () => {
      const storage = ownedTabStorage();
      if (storage.getItem(name) === raw) storage.removeItem(name);
    },
    bind: (binding: TriggerCreateBinding) => replace({ ...record, progress: undefined, binding }),
  };
}

export function readTriggerCreate(owner: string) {
  const raw = ownedTabStorage().getItem(storageKey(owner));
  return raw === null ? undefined : retained(owner, raw);
}

/** Only an editable, already created draft can be released by starting over. */
export function clearTriggerCreateBinding(owner: string) {
  const record = readTriggerCreate(owner);
  if (!record?.binding) return;
  // Remove the old form snapshot before releasing the association. Otherwise
  // a fresh editor could restore those values without their Trigger ID.
  const drafts = createDraftsStore(owner);
  try {
    const scope = formDraftKey(newTriggerDraftScope);
    if (drafts.getState().byScope[scope] !== undefined) {
      drafts.getState().clear(scope);
      if (!drafts.isDurable()) throw new Error('Could not clear the saved Trigger form.');
    }
    record.settle();
  } finally {
    drafts.close();
  }
}

export function retainTriggerCreate(owner: string, key: string, plan: TriggerSavePlan) {
  const storage = ownedTabStorage();
  const name = storageKey(owner);
  if (storage.getItem(name) !== null) throw new Error('A Trigger creation is already retained.');
  const raw = JSON.stringify({ version: 1, key, plan });
  // Send the decoded plan on the first attempt so a reload can replay the same body.
  const record = retained(owner, raw);
  storage.setItem(name, raw);
  return record;
}
