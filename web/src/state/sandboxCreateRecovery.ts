import { boolean, integer, object, optional, text } from '@cma/client';
import type { CreateSandboxInput } from '../api/types';
import { ownedTabStorage, sandboxCreationRecoveryPrefix } from './persisted';

export const sandboxCreationStorageMessage =
  'Sandbox creation needs browser session storage. Restore it and reopen this dialog.';

export class SandboxCreationStorageError extends Error {
  constructor() {
    super(sandboxCreationStorageMessage);
  }
}

const parseRequest = object({
  key: text,
  input: object({
    sandboxProfile: object({ id: text, revision: integer }),
    name: optional(text),
    trustConfirmed: optional(boolean),
    commandsDigest: optional(text),
  }),
  credentialOwner: optional(text),
});

interface SandboxCreateRequest {
  readonly key: string;
  readonly input: CreateSandboxInput;
  readonly credentialOwner?: string;
}

function storageKey(owner: string) {
  return sandboxCreationRecoveryPrefix + encodeURIComponent(owner);
}

export function readSandboxCreate(owner: string): SandboxCreateRequest | undefined {
  try {
    const raw = ownedTabStorage().getItem(storageKey(owner));
    if (raw === null) return undefined;
    const request = parseRequest(JSON.parse(raw));
    if (!/^[a-f\d]{8}(?:-[a-f\d]{4}){3}-[a-f\d]{12}$/i.test(request.key))
      throw new SandboxCreationStorageError();
    return request;
  } catch {
    throw new SandboxCreationStorageError();
  }
}

export function retainSandboxCreate(owner: string, request: SandboxCreateRequest) {
  try {
    if (readSandboxCreate(owner) !== undefined) throw new SandboxCreationStorageError();
    ownedTabStorage().setItem(storageKey(owner), JSON.stringify(request));
  } catch {
    throw new SandboxCreationStorageError();
  }
}

export function settleSandboxCreate(owner: string, key: string) {
  try {
    if (readSandboxCreate(owner)?.key === key) ownedTabStorage().removeItem(storageKey(owner));
  } catch {
    // If removal fails, the original key remains available for recovery.
  }
}
