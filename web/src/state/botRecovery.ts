type RecordKind = 'creation' | 'profile';

function storageKey(kind: RecordKind, owner: string) {
  const prefix = kind === 'creation' ? 'cma:bot-creation:' : 'cma:bot-father:';
  return prefix + JSON.stringify([location.origin, owner]);
}

const draftKey = 'cma:bot-father-draft:v1';

export function readBotRecovery(kind: RecordKind, owner: string) {
  return sessionStorage.getItem(storageKey(kind, owner));
}

export function writeBotRecovery(kind: RecordKind, owner: string, value: string | undefined) {
  const key = storageKey(kind, owner);
  if (value === undefined) sessionStorage.removeItem(key);
  else sessionStorage.setItem(key, value);
}

export function readBotSetupDraft() {
  return sessionStorage.getItem(draftKey);
}

export function writeBotSetupDraft(value: string | undefined) {
  if (value === undefined) sessionStorage.removeItem(draftKey);
  else sessionStorage.setItem(draftKey, value);
}
