import { agentDisplayTitle } from '../agent/presentation';
import { sandboxChildStatus } from '../sandbox/lifecycle';
import { sandboxHasParkedRuntimeUpdate } from '../vocabulary/parkedRuntimeUpdate';
import { sandboxStatusPresentation } from '../vocabulary/sandboxStatus';
import { statusLabel } from '../vocabulary/status';
import { taskPresentation } from './taskPresentation';
import type { TreeProps } from './treeTypes';

export interface ActionLabelTarget {
  readonly id: string;
  readonly label: string;
  readonly context?: readonly (string | undefined)[];
}

function normalizeLabelKey(label: string): string {
  return label.trim().replace(/\s+/g, ' ').toLowerCase();
}

function stripResourcePrefix(id: string): string {
  const match = /^[a-z]+_(.+)$/i.exec(id);
  return match?.[1] ?? id;
}

function cleanShortSlice(slice: string): string {
  return slice.replace(/^[-_]+/, '') || slice;
}

function shortIdentifiers(ids: readonly string[]): ReadonlyMap<string, string> {
  const uniqueIds = [...new Set(ids)];
  const tokens = uniqueIds.map((id) => ({ id, token: stripResourcePrefix(id) }));

  // Prefer a short trailing slice: timestamp-prefixed IDs diverge at the end,
  // while keeping full internal IDs out of screen-reader button names.
  for (let length = 6; length <= 12; length += 2) {
    const candidates = new Map<string, string>();
    for (const { id, token } of tokens) {
      const slice = token.length <= length ? token : token.slice(-length);
      candidates.set(id, cleanShortSlice(slice));
    }
    if (new Set(candidates.values()).size === uniqueIds.length) {
      return candidates;
    }
  }

  for (let length = 6; length <= 12; length += 2) {
    const candidates = new Map<string, string>();
    for (const { id, token } of tokens) {
      const slice = token.length <= length ? token : token.slice(0, length);
      candidates.set(id, cleanShortSlice(slice));
    }
    if (new Set(candidates.values()).size === uniqueIds.length) {
      return candidates;
    }
  }

  const fallback = new Map<string, string>();
  const used = new Set<string>();
  for (const { id, token } of tokens) {
    const base = token.length <= 10 ? token : `${token.slice(0, 4)}…${token.slice(-4)}`;
    let candidate = cleanShortSlice(base);
    let suffix = 2;
    while (used.has(candidate)) {
      candidate = `${cleanShortSlice(base)}-${suffix}`;
      suffix += 1;
    }
    used.add(candidate);
    fallback.set(id, candidate);
  }
  return fallback;
}

/**
 * Returns disambiguated target labels only for entries whose display label
 * collides with another distinct resource ID in the same navigation list.
 * Unique labels are omitted so controls keep concise "Options for <label>" names.
 */
export function duplicateActionTargetLabels(
  targets: readonly ActionLabelTarget[],
  includeIds = true,
): ReadonlyMap<string, string> {
  const groups = new Map<string, Map<string, ActionLabelTarget>>();
  for (const target of targets) {
    const key = normalizeLabelKey(target.label);
    const group = groups.get(key) ?? new Map<string, ActionLabelTarget>();
    if (!group.has(target.id)) {
      group.set(target.id, target);
    }
    groups.set(key, group);
  }

  const labels = new Map<string, string>();
  for (const group of groups.values()) {
    if (group.size < 2) continue;
    const entries = [...group.values()];
    const shortIds = includeIds ? shortIdentifiers(entries.map((entry) => entry.id)) : undefined;
    const descriptions = new Map<string, number>();
    for (const entry of entries) {
      const seen = new Set<string>([normalizeLabelKey(entry.label)]);
      const parts: string[] = [entry.label];
      for (const raw of entry.context ?? []) {
        const value = raw?.trim();
        if (!value) continue;
        const normalized = normalizeLabelKey(value);
        if (seen.has(normalized)) continue;
        seen.add(normalized);
        parts.push(value);
      }
      const shortId = shortIds?.get(entry.id);
      if (shortId) {
        parts.push(`ID ${shortId}`);
      }
      const description = parts.join(', ');
      const key = normalizeLabelKey(description);
      const occurrence = (descriptions.get(key) ?? 0) + 1;
      descriptions.set(key, occurrence);
      labels.set(entry.id, occurrence > 1 ? `${description}, item ${occurrence}` : description);
    }
  }
  return labels;
}

/**
 * Extracts the disambiguation suffix (parent context and/or short ID) from a
 * target label produced by `duplicateActionTargetLabels`.
 */
export function actionTargetContext(
  label: string,
  actionTargetLabel: string | undefined,
): string | undefined {
  if (actionTargetLabel === undefined) return undefined;
  const prefix = `${label}, `;
  return actionTargetLabel.startsWith(prefix)
    ? actionTargetLabel.slice(prefix.length)
    : actionTargetLabel !== label
      ? actionTargetLabel
      : undefined;
}

export function sandboxTreeActionLabels(
  groups: readonly { readonly items: readonly TreeProps['items'][number][] }[],
  refreshError: TreeProps['refreshError'],
  currentTask: TreeProps['currentTask'],
): {
  readonly sandboxes: ReadonlyMap<string, string>;
  readonly workspaces: ReadonlyMap<string, string>;
  readonly agents: ReadonlyMap<string, string>;
} {
  const sandboxTargets: ActionLabelTarget[] = [];
  const workspaceTargets: ActionLabelTarget[] = [];
  const agentTargets: ActionLabelTarget[] = [];

  for (const group of groups) {
    for (const { sandbox, workspaces } of group.items) {
      const presentation = sandboxStatusPresentation(sandbox);
      const parked = sandboxHasParkedRuntimeUpdate(sandbox);
      sandboxTargets.push({
        id: sandbox.id,
        label: sandbox.name,
        context: [presentation.label, creationTime(sandbox.createdAt)],
      });
      for (const workspace of workspaces) {
        if (workspace.status === 'removed') continue;
        workspaceTargets.push({
          id: workspace.id,
          label: workspace.path || workspace.name,
          context: [sandbox.name, creationTime(workspace.createdAt)],
        });
        for (const agent of workspace.agents) {
          if (agent.status === 'deleted') continue;
          const effectiveStatus = sandboxChildStatus(sandbox, agent.status);
          const task = parked
            ? taskPresentation(agent, sandbox, refreshError ? 'stale' : 'fresh', currentTask)
            : undefined;
          agentTargets.push({
            id: agent.id,
            label: agentDisplayTitle(agent),
            context: [task?.label ?? statusLabel(effectiveStatus), workspace.name, sandbox.name],
          });
        }
      }
    }
  }

  return {
    sandboxes: duplicateActionTargetLabels(sandboxTargets, false),
    workspaces: duplicateActionTargetLabels(workspaceTargets, false),
    agents: duplicateActionTargetLabels(agentTargets, false),
  };
}

function creationTime(value: string): string | undefined {
  const date = new Date(value);
  return Number.isFinite(date.getTime()) ? `Created ${date.toLocaleString()}` : undefined;
}
