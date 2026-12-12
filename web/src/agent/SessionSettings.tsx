import { createPortal } from 'react-dom';
import { AsyncStatus } from '../ui/AsyncStatus';
import type { AgentUsage } from '../api/types';
import { ComposerUsage } from './ComposerUsage';
import { useCallback, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { useCmaClient } from '../api/context';
import type { AgentSettingsView } from '../api/client';
import { useAgentModels } from '../data/agentDetails/models';
import { useAgentDetailRequest } from '../data/agentDetails/request';
import { useQuerySession } from '../data/queryIdentity';
import { Button } from '../ui/Button';
import { useSettingsEditor, type SettingsEditorAdapter } from './useSettingsEditor';
import { unconfirmedSettingsWarning, useUnconfirmedSettings } from './useUnconfirmedSettings';
import { parseSettingsIntentBody } from './settingsIntent';
import { agentTransportJournal } from './transport/journal';
import { tabStorage } from '../state/persisted';
import { Presence } from '../ui/Presence';
import { ModelEffortPicker } from './ModelEffortPicker';
import { PermissionChip } from './PermissionChip';
import type { SettingsApplyBlock } from './settingsApplyBlock';
import './ComposerSettings.css';

interface SessionSettingsProps {
  readonly statusSlot?: HTMLDivElement | null;
  readonly usage?: AgentUsage;
  readonly agentId: string;
  readonly viewerId?: string;
  readonly active: boolean;
  readonly runtimeReady: boolean;
  readonly applyBlockedBy?: SettingsApplyBlock;
  readonly authorizeUpdate?: (signal: AbortSignal) => Promise<void>;
}

const settingsProposal = (view: AgentSettingsView): AgentSettingsView => ({
  model: view.model,
  reasoning_effort: view.reasoning_effort,
  permission_mode: view.permission_mode,
});
const settingsFields = ['model', 'reasoning_effort', 'permission_mode'] as const;
const settingsFieldLabels = {
  model: 'model',
  reasoning_effort: 'reasoning effort',
  permission_mode: 'permission mode',
};
const applyBlockMessage: Record<SettingsApplyBlock, string> = {
  startup: 'Settings can be applied after the Agent finishes starting.',
  turn: 'Settings can be changed after the current turn finishes.',
  unavailable: 'Settings can be applied when the Agent is ready and idle.',
};
const sameSettings = (left: AgentSettingsView, right: AgentSettingsView) =>
  settingsFields.every((field) => left[field] === right[field]);

export function SessionSettings(props: SessionSettingsProps) {
  return <SessionSettingsForm key={JSON.stringify([props.viewerId, props.agentId])} {...props} />;
}

function SessionSettingsForm({
  statusSlot,
  agentId,
  viewerId,
  active,
  runtimeReady,
  applyBlockedBy,
  authorizeUpdate,
  usage,
}: SessionSettingsProps) {
  const busy = applyBlockedBy !== undefined;
  const client = useCmaClient();
  const readDetail = useAgentDetailRequest(agentId, viewerId);
  const { ready, subject } = useQuerySession();
  const canRead = ready && (!subject || !viewerId || subject === viewerId);
  const readSettings = useCallback(
    (signal: AbortSignal) =>
      readDetail('settings', signal, (active) =>
        client.readAgentSettings!(agentId, { signal: active }),
      ),
    [agentId, client, readDetail],
  );
  const [modelOpen, setModelOpen] = useState(false);
  const authorize = useRef(authorizeUpdate);
  useLayoutEffect(() => {
    authorize.current = authorizeUpdate;
  }, [authorizeUpdate]);
  const adapter = useMemo<
    SettingsEditorAdapter<AgentSettingsView, AgentSettingsView, AgentSettingsView>
  >(
    () => ({
      update: async (body, options) => {
        await authorize.current?.(options.signal);
        options.signal.throwIfAborted();
        return client.updateAgentSettings!(agentId, body, options);
      },
      proposal: settingsProposal,
      body: (_view, proposal) => ({ ...settingsProposal(proposal), model: proposal.model.trim() }),
      equal: sameSettings,
      pending: (view) => view.pending === true,
      mergeFields: settingsFields,
      retention: viewerId
        ? {
            journal: () =>
              agentTransportJournal(tabStorage(), viewerId, agentId).settingsIntent(
                'settings',
                parseSettingsIntentBody,
              ),
            proposal: settingsProposal,
          }
        : undefined,
    }),
    [client, agentId, viewerId],
  );
  const editor = useSettingsEditor(
    adapter,
    canRead ? readSettings : undefined,
    active && !!client.readAgentSettings,
    { finishAdmittedOnReadRefresh: true },
  );
  const { proposal: value, snapshot: saved, intent } = editor;
  const error = editor.failure?.message;
  const pending = editor.saving;
  const confirmed = editor.confirmed;
  useUnconfirmedSettings(intent !== undefined && !viewerId);
  const {
    models,
    loading: modelsLoading,
    error: modelsError,
    retry: retryModels,
  } = useAgentModels(client, agentId, viewerId, active && runtimeReady && modelOpen, busy);
  const modelChanged = value !== undefined && saved !== undefined && value.model !== saved.model;
  const catalogUnverified = modelsLoading || modelsError !== undefined;
  const modelChangeUnverified = !intent && modelChanged && catalogUnverified;
  const unavailableModelChange =
    modelChanged &&
    !catalogUnverified &&
    !models.some((model) => model.id === value.model && model.available);
  const draft =
    unavailableModelChange && !intent && value && saved ? { ...value, model: saved.model } : value;
  const changedFields =
    draft && saved ? settingsFields.filter((field) => draft[field] !== saved[field]) : [];
  const changed = changedFields.length > 0;
  const update = async () => {
    if (busy || !runtimeReady || !draft || !editor.canApply || modelChangeUnverified) return;
    if (!intent) editor.edit(draft);
    await editor.apply();
  };
  if (!client.readAgentSettings || !client.updateAgentSettings)
    return (
      <>
        <span className="agent-settings__loading">Settings unavailable</span>
        <ComposerUsage usage={usage} />
      </>
    );
  const locked = editor.locked;
  const feedback = (
    <div className="agent-settings__status">
      {changed && !intent && !pending ? (
        <AsyncStatus as="p" live="polite">
          {draft?.model === ''
            ? 'Choose a model to apply these settings.'
            : `Unapplied changes to ${changedFields.map((field) => settingsFieldLabels[field]).join(', ')}.`}
        </AsyncStatus>
      ) : null}
      {editor.pending ? (
        <AsyncStatus as="p" live="polite">
          Waiting for the runtime to confirm these settings.
        </AsyncStatus>
      ) : null}
      {applyBlockedBy && changed ? (
        <AsyncStatus as="p" live="polite">
          {applyBlockMessage[applyBlockedBy]}
        </AsyncStatus>
      ) : null}
      {modelChangeUnverified && !busy ? (
        <AsyncStatus as="p" live="polite">
          {modelsError
            ? 'Open model settings to retry checking availability before applying.'
            : 'Checking model availability before applying.'}
        </AsyncStatus>
      ) : null}
      {intent ? (
        <AsyncStatus as="p" live="polite">
          {unconfirmedSettingsWarning(viewerId)}
        </AsyncStatus>
      ) : null}
      {editor.waiting ? (
        <AsyncStatus as="p" live="polite">
          Waiting before another request is allowed.
        </AsyncStatus>
      ) : null}
      {error ? <p role="alert">{error}</p> : null}
      {error && draft ? (
        <Button size="sm" disabled={editor.busy || editor.waiting} onClick={editor.refresh}>
          Refresh current settings
        </Button>
      ) : null}
      <Presence>
        {confirmed ? (
          <AsyncStatus as="p" live="polite">
            Settings applied to this Agent.
          </AsyncStatus>
        ) : null}
      </Presence>
      {draft && (changed || intent !== undefined || pending) ? (
        <Button
          size="sm"
          placement="agent-settings__apply"
          disabled={
            !editor.canApply ||
            busy ||
            !runtimeReady ||
            modelChangeUnverified ||
            !draft.model.trim() ||
            (!intent && !changed)
          }
          onClick={() => void update()}
        >
          {pending ? 'Applying settings…' : intent ? 'Retry settings update' : 'Apply settings'}
        </Button>
      ) : !draft && error ? (
        <Button
          size="sm"
          placement="agent-settings__apply"
          disabled={editor.busy || editor.waiting}
          onClick={editor.refresh}
        >
          Retry settings
        </Button>
      ) : null}
    </div>
  );
  return (
    <>
      {draft && saved ? (
        <>
          <ModelEffortPicker
            open={modelOpen}
            onOpenChange={setModelOpen}
            value={draft}
            saved={saved}
            models={models}
            modelsLoading={modelsLoading}
            modelsError={modelsError}
            onRetryModels={retryModels}
            disabled={locked}
            onChange={editor.edit}
          />
          <PermissionChip
            value={draft.permission_mode}
            appliedValue={locked ? undefined : saved.permission_mode}
            disabled={locked}
            onChange={(permission_mode) => editor.edit({ ...draft, permission_mode })}
          />
        </>
      ) : error ? null : (
        <AsyncStatus as="p" live="polite" className="agent-settings__loading">
          Loading Agent settings…
        </AsyncStatus>
      )}
      <ComposerUsage usage={usage} />
      {statusSlot ? createPortal(feedback, statusSlot) : feedback}
    </>
  );
}
