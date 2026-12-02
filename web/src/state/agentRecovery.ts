import type { BrowserControlScope } from '@cma/client';
import type { MessageVote } from '../api/client';
import type { FeedbackReason, FeedbackReasonRequest } from '../api/feedbackTypes';
import {
  validAccessServices,
  validGithubConnectionApproval,
  type GithubConnectionApproval,
} from '../agent/accessRequests';

export interface AccessDecision {
  readonly key: string;
  readonly action: 'approve' | 'deny';
  readonly services: readonly string[];
  readonly githubConnection?: GithubConnectionApproval;
}
export function accessDecisionStorageKey(owner: string, agentId: string, requestId: string) {
  return `cma:agent-access:${JSON.stringify([location.origin, owner, agentId, requestId])}`;
}
export function loadAccessDecision(
  owner: string | undefined,
  agentId: string,
  requestId: string,
): { intent?: AccessDecision; error?: string } {
  try {
    if (!owner) throw new Error();
    const raw = sessionStorage.getItem(accessDecisionStorageKey(owner, agentId, requestId));
    if (raw === null) return {};
    const saved = JSON.parse(raw) as { version?: number; intent?: AccessDecision };
    const intent = saved.intent;
    if (
      saved.version !== 1 ||
      !intent ||
      typeof intent.key !== 'string' ||
      !/^[a-zA-Z0-9-]{1,200}$/.test(intent.key) ||
      !['approve', 'deny'].includes(intent.action) ||
      !Array.isArray(intent.services) ||
      (intent.action === 'approve' && !validAccessServices(intent.services)) ||
      (intent.action === 'deny' && intent.services.length !== 0) ||
      (intent.githubConnection !== undefined &&
        (intent.action !== 'approve' || !validGithubConnectionApproval(intent.githubConnection)))
    )
      throw new Error();
    return { intent };
  } catch {
    return {
      error:
        'The saved access decision could not be read. Restore your browser session before continuing.',
    };
  }
}
export function saveAccessDecision(
  owner: string | undefined,
  agentId: string,
  requestId: string,
  intent?: AccessDecision,
) {
  if (!owner) throw new Error('Your account could not be verified. Open the Agent again.');
  const key = accessDecisionStorageKey(owner, agentId, requestId);
  if (intent) sessionStorage.setItem(key, JSON.stringify({ version: 1, intent }));
  else sessionStorage.removeItem(key);
}

export interface ScopeUpdateIntent {
  readonly key: string;
  readonly services: readonly string[];
  readonly expectedServices: readonly string[];
  readonly requestId?: string;
}
function scopeUpdateKey(owner: string, agent: string) {
  return `cma:scope-update:${JSON.stringify([location.origin, owner, agent])}`;
}
export function loadScopeUpdate(owner: string | undefined, agent: string) {
  if (!owner) return {};
  try {
    const raw = sessionStorage.getItem(scopeUpdateKey(owner, agent));
    if (raw === null) return {};
    const saved = JSON.parse(raw) as { version?: number; intent?: ScopeUpdateIntent };
    const intent = saved.intent;
    if (
      saved.version !== 1 ||
      !intent ||
      typeof intent.key !== 'string' ||
      !/^[a-zA-Z0-9-]{1,200}$/.test(intent.key) ||
      !validAccessServices(intent.services) ||
      !validAccessServices(intent.expectedServices) ||
      (intent.requestId !== undefined &&
        (!intent.requestId || typeof intent.requestId !== 'string'))
    )
      throw new Error();
    return { intent };
  } catch {
    return {
      error:
        'The saved scope update could not be read. Restore browser session storage before continuing.',
    };
  }
}
export function saveScopeUpdate(owner: string, agent: string, intent?: ScopeUpdateIntent) {
  const key = scopeUpdateKey(owner, agent);
  if (intent) sessionStorage.setItem(key, JSON.stringify({ version: 1, intent }));
  else sessionStorage.removeItem(key);
}

export interface ReasonDraft {
  readonly reasons: readonly FeedbackReason[];
  readonly comment: string;
  readonly pending?: FeedbackReasonRequest;
}
const drafts = new Map<string, Record<string, ReasonDraft>>();
let draftViewer: string | undefined;

export function feedbackAuthority(viewer: string | undefined, enabled: boolean) {
  if (draftViewer !== viewer || !enabled) drafts.clear();
  draftViewer = viewer;
}

export function reasonDraft(agent: string, viewer: string, message: string) {
  return drafts.get(key(agent, viewer))?.[message];
}

export function retainReasonDraft(
  agent: string,
  viewer: string,
  message: string,
  draft: ReasonDraft | undefined,
) {
  const scope = key(agent, viewer);
  const entries = { ...drafts.get(scope) };
  if (draft) entries[message] = draft;
  else delete entries[message];
  if (Object.keys(entries).length) drafts.set(scope, entries);
  else drafts.delete(scope);
}

const fallback = new Map<string, Record<string, MessageVote>>();

function key(agentId: string, viewerId: string) {
  return `cma:message-feedback:pending:${JSON.stringify([viewerId, agentId])}`;
}

export function pendingFeedback(agentId: string, viewerId: string): Record<string, MessageVote> {
  const scope = key(agentId, viewerId);
  const retained = fallback.get(scope);
  if (retained) return retained;
  try {
    const value: unknown = JSON.parse(sessionStorage.getItem(scope) ?? '{}');
    if (!value || typeof value !== 'object' || Array.isArray(value)) return {};
    return Object.fromEntries(
      Object.entries(value).filter(
        ([messageId, vote]) =>
          /^event:[1-9]\d*$/.test(messageId) && (vote === null || vote === 'up' || vote === 'down'),
      ),
    );
  } catch {
    return fallback.get(scope) ?? {};
  }
}

export function retainFeedback(
  agentId: string,
  viewerId: string,
  messageId: string,
  vote: MessageVote | undefined,
) {
  const scope = key(agentId, viewerId);
  const entries = { ...pendingFeedback(agentId, viewerId) };
  if (vote === undefined) delete entries[messageId];
  else entries[messageId] = vote;
  try {
    if (Object.keys(entries).length === 0) sessionStorage.removeItem(scope);
    else sessionStorage.setItem(scope, JSON.stringify(entries));
    fallback.delete(scope);
  } catch {
    fallback.set(scope, entries);
  }
}

export function controlRecovery(
  accountId: string,
  agentId: string,
  incarnation: string,
  contextId: string,
) {
  const key = `cma-browser-control:${JSON.stringify([accountId, agentId, incarnation, contextId])}`;
  const read = (): BrowserControlScope | undefined => {
    try {
      const saved = sessionStorage.getItem(key);
      if (!saved || saved.length > 2048) return;
      const value: unknown = JSON.parse(saved);
      if (!value || typeof value !== 'object') return;
      const record = value as Record<string, unknown>;
      if (
        record.runtime_incarnation !== incarnation ||
        record.context_id !== contextId ||
        typeof record.client_id !== 'string' ||
        record.client_id.length > 64 ||
        typeof record.client_key !== 'string' ||
        record.client_key.length !== 36 ||
        typeof record.operation_id !== 'string' ||
        record.operation_id.length > 64
      )
        return;
      return {
        runtime_incarnation: incarnation,
        context_id: contextId,
        client_id: record.client_id,
        client_key: record.client_key,
        operation_id: record.operation_id,
      };
    } catch {
      return;
    }
  };
  return {
    read,
    save(value: BrowserControlScope) {
      try {
        sessionStorage.setItem(
          key,
          JSON.stringify({
            runtime_incarnation: incarnation,
            context_id: contextId,
            client_id: value.client_id,
            client_key: value.client_key,
            operation_id: value.operation_id,
          }),
        );
      } catch {
        return;
      }
    },
    clear(operationId?: string) {
      try {
        if (operationId && read()?.operation_id === operationId) sessionStorage.removeItem(key);
      } catch {
        return;
      }
    },
  };
}
