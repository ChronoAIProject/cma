import { tabStorage } from './persisted';

type RecordKind = 'creation' | 'profile';

function storageKey(kind: RecordKind, owner: string) {
  const prefix = kind === 'creation' ? 'cma:bot-creation:' : 'cma:bot-father:';
  return prefix + JSON.stringify([location.origin, owner]);
}

export function readBotRecovery(kind: RecordKind, owner: string) {
  return tabStorage().getItem(storageKey(kind, owner));
}

export function writeBotRecovery(kind: RecordKind, owner: string, value: string | undefined) {
  const key = storageKey(kind, owner);
  if (value === undefined) tabStorage().removeItem(key);
  else tabStorage().setItem(key, value);
}
