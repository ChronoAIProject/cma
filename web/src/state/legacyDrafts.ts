import { storeAttachments } from '../agent/draftAttachments';
import { agentDraftKey, agentDraftPrefix, parseAgentDraft } from '../agent/draftStorage';
import { parseLegacyTaskDraft, parseTaskDraftRecord } from '../create/taskDraftStorage';
import { preparationDraftPrefix } from '../preparation/preparationDraftIdentity';
import { parsePreparationDraft } from '../preparation/preparationDraftStorage';
import { newChannelDraftKey, parseNewChannelDraft } from '../services/channelForm/newChannelDraft';

import { tabStorage } from './tabStorage';

/** Even an unreadable record identifies a previous personal draft on access loss. */
export function hasLegacyAgentDraft(owner: string, agentId: string): boolean {
  return tabStorage().getItem(agentDraftKey(owner, agentId)) !== null;
}

const taskPrefix = 'cma:task-draft:';
const taskV3Prefix = 'cma:task-draft:v3:';
const prefixes = [agentDraftPrefix, preparationDraftPrefix, taskV3Prefix, taskPrefix];

type LegacyScope = readonly [string, string, ...unknown[]];

function ownedScope(key: string, prefix: string, owner: string): LegacyScope | undefined {
  const tuple: unknown = JSON.parse(key.slice(prefix.length));
  if (!Array.isArray(tuple) || tuple[0] !== location.origin || tuple[1] !== owner) return;
  return [tuple[0], tuple[1], ...tuple.slice(2)];
}

function identifier(value: unknown): value is string {
  return typeof value === 'string' && value.length > 0 && value.length <= 256;
}

function optionalIdentifier(value: unknown): value is string | null {
  return value === null || identifier(value);
}

function readOwnedDraft(prefix: string, scope: LegacyScope, raw: string): string | undefined {
  const [, owner, first, second, third] = scope;
  if (prefix === agentDraftPrefix && scope.length === 3 && identifier(first)) {
    const draft = parseAgentDraft(raw, owner, first);
    return JSON.stringify({
      version: 1,
      owner,
      agentId: first,
      text: draft.content,
      revision: draft.revision,
      attachments: storeAttachments(draft.attachments),
      commandKey: draft.commandKey,
    });
  }
  if (
    prefix === preparationDraftPrefix &&
    scope.length === 5 &&
    optionalIdentifier(first) &&
    optionalIdentifier(second) &&
    identifier(third)
  ) {
    const identity = {
      owner,
      workspaceId: first ?? undefined,
      sandboxId: second ?? undefined,
      intentKey: third,
    };
    const { revision, text, binding } = parsePreparationDraft(raw, identity);
    return JSON.stringify({
      version: 1,
      scope: identity,
      revision,
      text,
      binding: binding && {
        operationId: binding.operationId,
        agentId: binding.agentId,
        workspaceId: binding.workspaceId,
        sandboxId: binding.sandboxId,
        worktreeId: binding.worktreeId,
      },
    });
  }
  if (
    (prefix === taskV3Prefix || prefix === taskPrefix) &&
    scope.length === 4 &&
    optionalIdentifier(first) &&
    optionalIdentifier(second)
  ) {
    if (prefix === taskPrefix) return JSON.stringify({ draft: parseLegacyTaskDraft(raw) });
    const { draft, recoverable } = parseTaskDraftRecord(raw);
    return JSON.stringify({ draft, recoverable });
  }
}

export function readLegacyDrafts(owner: string, storage: Storage): Record<string, string> {
  const entries: [string, string][] = [];
  let invalidEntry = false;
  for (let index = 0; index < storage.length; index += 1) {
    const key = storage.key(index);
    if (!key) continue;
    const prefix = prefixes.find((candidate) => key.startsWith(candidate));
    if (!prefix) continue;
    let scope: LegacyScope | undefined;
    try {
      scope = ownedScope(key, prefix, owner);
    } catch {
      invalidEntry = true;
    }
    if (!scope) continue;
    const raw = storage.getItem(key);
    if (raw === null) continue;
    try {
      const draft = readOwnedDraft(prefix, scope, raw);
      if (draft !== undefined) entries.push([key, draft]);
      else invalidEntry = true;
    } catch {
      invalidEntry = true;
    }
  }
  const channelRaw = storage.getItem(newChannelDraftKey);
  if (channelRaw !== null) {
    try {
      const channel = parseNewChannelDraft(owner, channelRaw);
      if (channel !== undefined)
        entries.push([newChannelDraftKey, JSON.stringify({ owner, ...channel })]);
    } catch {
      invalidEntry = true;
    }
  }
  if (invalidEntry)
    console.warn('Some legacy drafts could not be imported. Their records were preserved.');
  return Object.fromEntries(entries);
}
