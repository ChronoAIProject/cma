import type { MessageVote } from '../api/client';
import type { FeedbackReason, FeedbackReasonRequest } from '../api/feedbackTypes';
import {
  validAccessServices,
  validGithubConnectionApproval,
  type GithubConnectionApproval,
} from '../agent/accessRequests';
import { tabStorage } from './persisted';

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
    const raw = tabStorage().getItem(accessDecisionStorageKey(owner, agentId, requestId));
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
  if (intent) tabStorage().setItem(key, JSON.stringify({ version: 1, intent }));
  else tabStorage().removeItem(key);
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

export function clearAgentFeedbackRecovery() {
  feedbackAuthority(undefined, false);
  fallback.clear();
}

function key(agentId: string, viewerId: string) {
  return `cma:message-feedback:pending:${JSON.stringify([viewerId, agentId])}`;
}

export function pendingFeedback(agentId: string, viewerId: string): Record<string, MessageVote> {
  const scope = key(agentId, viewerId);
  const retained = fallback.get(scope);
  if (retained) return retained;
  try {
    const value: unknown = JSON.parse(tabStorage().getItem(scope) ?? '{}');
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
    if (Object.keys(entries).length === 0) tabStorage().removeItem(scope);
    else tabStorage().setItem(scope, JSON.stringify(entries));
    fallback.delete(scope);
  } catch {
    fallback.set(scope, entries);
  }
}
