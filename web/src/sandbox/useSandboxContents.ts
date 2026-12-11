import { useEffect, useRef, useState } from 'react';
import type { CmaWebClient } from '../api/client';
import { detailReadSource } from '../api/detailReads';
import { useResourceAuthority, resourceScopeId } from '../data/resourceQuery';
import { useScheduledRead, type ReadObservation, type ReadResult } from '../data/readScheduler';
import { PROLONGED_POLL_MS, unchangedPollMaximum } from './pollDelay';
import type { SandboxDetail } from '../api/types';
import { useOwnerViews, type SandboxContents } from '../resources/retainedOwnerViews';

const retainedObservations = new WeakMap<
  SandboxContents,
  { key: string; read: ReadResult<SandboxContents> }
>();

function contentsKey(sandbox: SandboxDetail) {
  return JSON.stringify([
    sandbox.id,
    sandbox.revision,
    sandbox.workspaces.map(({ id, status, agentCount, worktreeCount }) =>
      [id, status, agentCount, worktreeCount].join(':'),
    ),
  ]);
}

/**
 * The owner's view of what a Sandbox holds: its pinned settings, its
 * Workspaces and their Agents.
 *
 * Several parts of the Sandbox page read the same children, so they are
 * loaded once here. Values start from the retained owner view when it belongs
 * to the same viewer and client, and a partial failure is reported rather
 * than shown as an empty Sandbox. Callers key the component that owns this
 * hook by Sandbox, owner and pinned profile, so none of these values can
 * outlive the identity they were read for.
 */
export function useSandboxContents({
  client,
  sandbox,
  readEnabled,
}: {
  readonly client: CmaWebClient;
  readonly sandbox: SandboxDetail;
  readonly readEnabled: boolean;
}) {
  const ownerViews = useOwnerViews();
  const views =
    ownerViews?.client === detailReadSource(client) &&
    sandbox.owner === ownerViews.viewerId &&
    !['retiring', 'retired'].includes(sandbox.status)
      ? ownerViews
      : undefined;
  const { subject, epoch } = useResourceAuthority();
  const source = resourceScopeId(detailReadSource(client));
  const viewer = subject ?? sandbox.owner ?? null;
  const { agentProvider, modelAccess } = sandbox;
  const pinned = agentProvider !== undefined && modelAccess !== undefined;
  const profileKey = JSON.stringify(sandbox.profile);
  const retainedSettings = views?.settings.get(sandbox.id);
  const settingsRead = useScheduledRead({
    initial:
      retainedSettings?.profileKey === profileKey ? { value: retainedSettings.value } : undefined,
    identity: [viewer, epoch, 'manager', 'sandbox', sandbox.id, 'settings', source, profileKey],
    resourceClass: 'conversation',
    activity: 'idle',
    enabled: readEnabled && !pinned,
    read: async (signal) => ({
      value: await client.readSandboxProfileSettings(sandbox.profile, { signal }),
    }),
  });
  const key = contentsKey(sandbox);
  const retained = views?.contents.get(sandbox.id);
  const initial = retained && retainedObservations.get(retained);
  const workspaceIds = sandbox.workspaces
    .filter((row) => row.status !== 'removed')
    .map((row) => row.id);
  const resetCadence = useRef(false);
  const childRead = useScheduledRead<SandboxContents>({
    identity: [viewer, epoch, 'manager', 'sandbox', sandbox.id, 'contents', source, key],
    resourceClass: 'report',
    initial: initial?.key === key ? initial.read : undefined,
    activity: 'idle',
    enabled: readEnabled,
    read: async (signal, publish, previous) => {
      const value = await readContents(
        client,
        sandbox.id,
        workspaceIds,
        signal,
        publish,
        previous?.value,
      );
      const reset = resetCadence.current;
      resetCadence.current = false;
      return scheduleContents(value, reset ? undefined : previous);
    },
  });
  const settings = pinned
    ? { agentProvider, modelAccess, nyxidServices: sandbox.nyxidServices ?? [] }
    : observed(settingsRead.observation);
  const contents = observed(childRead.observation);
  const scope = JSON.stringify([viewer, epoch, source, sandbox.id]);
  const [latest, setLatest] = useState<{ scope: string; contents: SandboxContents }>();
  if (contents && latest?.contents !== contents) setLatest({ scope, contents });
  useEffect(() => {
    if (!views || pinned || settingsRead.observation.kind === 'pending') return;
    if (settingsRead.observation.kind === 'error') views.settings.delete(sandbox.id);
    else if (JSON.stringify(views.sandboxes.get(sandbox.id)?.sandbox.profile) === profileKey)
      views.settings.put(sandbox.id, { profileKey, value: settingsRead.observation.result.value });
  }, [views, pinned, sandbox.id, profileKey, settingsRead.observation]);
  useEffect(() => {
    if (
      !views ||
      !contents ||
      childRead.observation.kind !== 'ready' ||
      childRead.observation.refreshing
    )
      return;
    const parent = views.sandboxes.get(sandbox.id)?.sandbox;
    if (parent && contentsKey(parent) === key) {
      if (contents.failed) views.contents.delete(sandbox.id);
      else {
        retainedObservations.set(contents, { key, read: childRead.observation.result });
        views.contents.put(sandbox.id, contents);
      }
    }
  }, [views, contents, childRead.observation, sandbox.id, key]);
  return {
    settings,
    settingsLoaded: pinned || settingsRead.observation.kind !== 'pending',
    contents: contents ?? (latest?.scope === scope ? latest.contents : retained),
    retry: () => {
      resetCadence.current = true;
      childRead.refresh('user');
      settingsRead.refresh('user');
    },
  };
}

function observed<T>(observation: ReadObservation<T>) {
  return observation.kind === 'ready' ? observation.result.value : undefined;
}

function scheduleContents(value: SandboxContents, previous?: ReadResult<SandboxContents>) {
  const now = Date.now();
  const unchanged =
    !value.failed &&
    !previous?.value.failed &&
    JSON.stringify(value) === JSON.stringify(previous?.value);
  const since = unchanged ? (previous?.observedAt ?? now) : now;
  return {
    value,
    observedAt: since,
    refreshAt:
      now + (value.failed ? 5000 : Math.max(PROLONGED_POLL_MS, unchangedPollMaximum(now - since))),
  };
}

async function readContents(
  client: CmaWebClient,
  sandboxId: string,
  workspaceIds: readonly string[],
  signal: AbortSignal,
  publish: (value: SandboxContents) => void,
  previous?: SandboxContents,
): Promise<SandboxContents> {
  const rows = await Promise.allSettled(
    workspaceIds.map(async (id) => {
      const workspace = await client.readWorkspace(id, { signal });
      if (workspace.id !== id || workspace.sandboxId !== sandboxId)
        throw new Error('Workspace identity mismatch');
      return workspace;
    }),
  );
  signal.throwIfAborted();
  const workspaces = fulfilled(rows);
  const failed = rows.length !== workspaces.length;
  publish({
    workspaces,
    agents:
      previous?.agents.filter((agent) =>
        workspaces.some((workspace) =>
          workspace.agents.some(
            (row) =>
              row.id === agent.id &&
              row.profile.id === agent.profile.id &&
              row.profile.revision === agent.profile.revision,
          ),
        ),
      ) ?? [],
    failed: failed || previous?.failed === true,
  });
  const results = await Promise.allSettled(
    workspaces.flatMap((workspace) =>
      workspace.agents
        .filter((agent) => agent.status !== 'deleted')
        .map(async (row) => {
          const agent = await client.readAgent(row.id, { signal });
          if (
            agent.id !== row.id ||
            agent.sandbox.id !== sandboxId ||
            agent.workspace.id !== workspace.id ||
            agent.worktree.id !== row.worktreeId
          )
            throw new Error('Agent identity mismatch');
          return agent;
        }),
    ),
  );
  signal.throwIfAborted();
  const agents = fulfilled(results);
  return { workspaces, agents, failed: failed || results.length !== agents.length };
}

function fulfilled<T>(results: readonly PromiseSettledResult<T>[]) {
  return results.flatMap((result) => (result.status === 'fulfilled' ? [result.value] : []));
}
