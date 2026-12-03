import { enumeration, integer, object, text, type Output } from '../api-client/schema';
import { triggerContent } from '../api-client/trigger-authoring/types';
import { ownedTabStorage } from './persisted';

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
});

function storageKey(owner: string) {
  return `cma:trigger-create:user:${encodeURIComponent(owner)}`;
}

function decode(raw: string) {
  const record = recoveryRecord(JSON.parse(raw));
  if (
    record.version !== 1 ||
    !/^[a-f\d]{8}-[a-f\d]{4}-4[a-f\d]{3}-[89ab][a-f\d]{3}-[a-f\d]{12}$/i.test(record.key) ||
    record.plan.step > 4
  )
    throw new Error('Invalid Trigger creation recovery record.');
  return record;
}

function retained(owner: string, raw: string) {
  const name = storageKey(owner);
  return {
    ...decode(raw),
    assertCurrent: () => {
      if (ownedTabStorage().getItem(name) !== raw)
        throw new Error('Trigger creation recovery is no longer current.');
    },
    settle: () => {
      const storage = ownedTabStorage();
      if (storage.getItem(name) === raw) storage.removeItem(name);
    },
  };
}

export function readTriggerCreate(owner: string) {
  const raw = ownedTabStorage().getItem(storageKey(owner));
  return raw === null ? undefined : retained(owner, raw);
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
