import { createPortal } from 'react-dom';
import { AsyncStatus } from '../ui/AsyncStatus';
import type { AgentUsage } from '../api/types';
import { ComposerUsage } from './ComposerUsage';
import {
  useCallback,
  useEffect,
  useEffectEvent,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import { useCmaClient } from '../api/context';
import type { AgentSettingsView } from '../api/client';
import { useAgentModels } from '../data/agentDetails/models';
import { useAgentDetailRequest } from '../data/agentDetails/request';
import { useQuerySession } from '../data/queryIdentity';
import { Button } from '../ui/Button';
import { IconRefreshOutline14 } from '../ui/icons';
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
  readonly beforeSend?: (wait: (() => Promise<boolean>) | null) => void;
  readonly statusSlot?: HTMLDivElement | null;
  readonly usage?: AgentUsage;
  readonly agentId: string;
  readonly viewerId?: string;
  readonly active: boolean;
  readonly runtimeReady: boolean;
  readonly applyBlockedBy?: SettingsApplyBlock;
  readonly rechecking?: boolean;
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

export function useSettingsBeforeSend() {
  const [beforeSend, setBeforeSend] = useState<(() => Promise<boolean>) | null>(null);
  const registerBeforeSend = useCallback((wait: (() => Promise<boolean>) | null) => {
    setBeforeSend(() => wait);
  }, []);
  return { beforeSend, registerBeforeSend };
}

export function SessionSettings(props: SessionSettingsProps) {
  return <SessionSettingsForm key={JSON.stringify([props.viewerId, props.agentId])} {...props} />;
}

function SessionSettingsForm({
  beforeSend,
  statusSlot,
  agentId,
  viewerId,
  active,
  runtimeReady,
  applyBlockedBy,
  authorizeUpdate,
  rechecking = false,
  usage,
}: SessionSettingsProps) {
  const busy = rechecking || applyBlockedBy !== undefined;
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
      resource: { source: client, agentId, viewerId, operation: 'settings' },
      update: async (body, options) => {
        const signal = AbortSignal.any([options.signal, AbortSignal.timeout(15_000)]);
        await authorize.current?.(signal);
        signal.throwIfAborted();
        const next = await client.updateAgentSettings!(agentId, body, { ...options, signal });
        if (!sameSettings(next, body)) throw new Error('Settings were not confirmed.');
        return next;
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
  const { proposal, snapshot: saved, intent } = editor;
  const [choice, setChoice] = useState<Pick<AgentSettingsView, 'model' | 'reasoning_effort'>>();
  const value = proposal && choice ? { ...proposal, ...choice } : proposal;
  const error = editor.failure?.message;
  const pending = editor.saving;
  const [manual, setManual] = useState(false);
  const confirmed = manual && editor.confirmed;
  useUnconfirmedSettings(intent !== undefined && !viewerId);
  const {
    models,
    loading: modelsLoading,
    error: modelsError,
    retry: retryModels,
  } = useAgentModels(
    client,
    agentId,
    viewerId,
    active &&
      runtimeReady &&
      (modelOpen || (choice !== undefined && choice.model !== saved?.model)),
    busy,
  );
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
  const permissionChanged = changedFields.includes('permission_mode');
  const automatic = changedFields.some((field) => field !== 'permission_mode');
  const canSaveChoice =
    !busy && runtimeReady && editor.canApply && !intent && !modelChangeUnverified;
  const saveChoice = useEffectEvent(() => {
    if (!choice || !canSaveChoice || !draft || !saved) return;
    setChoice(undefined);
    editor.edit(draft);
    if (!automatic || !draft.model.trim()) return;
    // A model selection must never confirm a separate permission change.
    void editor.apply({ ...draft, permission_mode: saved.permission_mode });
  });
  useEffect(() => {
    if (!choice || !canSaveChoice) return;
    const timer = setTimeout(saveChoice, 0);
    return () => clearTimeout(timer);
  }, [choice, canSaveChoice]);
  const waitingSend = useRef<((applied?: AgentSettingsView) => void) | undefined>(undefined);
  const [sendIssue, setSendIssue] = useState<'expired' | 'changed'>();
  const requestedModel = draft?.model;
  const requestedEffort = draft?.reasoning_effort;
  // A new turn may defer an unsaved choice, but cannot bypass an in-flight write.
  const sendUsesChoice = applyBlockedBy !== 'turn' && applyBlockedBy !== 'startup';
  const savingChoice =
    runtimeReady && ((sendUsesChoice && choice !== undefined) || pending || editor.pending);
  useLayoutEffect(() => {
    if (!beforeSend) return;
    const refused = !active || !runtimeReady || !!error || (!!modelsError && modelChangeUnverified);
    const unconfirmed = (sendUsesChoice && automatic) || intent?.phase === 'uncertain';
    if (refused || !savingChoice) {
      waitingSend.current?.(
        !refused && (!busy || applyBlockedBy === 'turn') && !automatic && !intent
          ? saved
          : undefined,
      );
      waitingSend.current = undefined;
    }
    if (savingChoice && !refused) {
      beforeSend(
        () =>
          new Promise<boolean>((resolve) => {
            if (waitingSend.current) return resolve(false);
            setSendIssue(undefined);
            const timer = setTimeout(() => {
              waitingSend.current = undefined;
              setSendIssue('expired');
              resolve(false);
            }, 10_000);
            waitingSend.current = (applied) => {
              clearTimeout(timer);
              // A catalog refresh can revert the model while this send is waiting.
              const matches =
                applied?.model === requestedModel && applied?.reasoning_effort === requestedEffort;
              if (applied && !matches) setSendIssue('changed');
              resolve(!!applied && matches);
            };
          }),
      );
    } else if (unconfirmed) {
      beforeSend(() => Promise.resolve(false));
    } else if (sendIssue === 'changed') {
      beforeSend(() => {
        setSendIssue(undefined);
        return Promise.resolve(true);
      });
    } else beforeSend(null);
    return () => {
      beforeSend(null);
    };
  }, [
    active,
    applyBlockedBy,
    automatic,
    beforeSend,
    busy,
    error,
    intent,
    modelChangeUnverified,
    modelsError,
    requestedEffort,
    requestedModel,
    runtimeReady,
    saved,
    savingChoice,
    sendIssue,
    sendUsesChoice,
  ]);
  useLayoutEffect(() => () => waitingSend.current?.(), []);
  const update = async () => {
    if (busy || !runtimeReady || !draft || !editor.canApply || modelChangeUnverified) return;
    setManual(true);
    if (!intent) editor.edit(draft);
    await editor.apply();
  };
  if (!client.readAgentSettings || !client.updateAgentSettings)
    return (
      <>
        <span className="agent-settings__loading">Settings unavailable</span>
        <ComposerUsage usage={usage} disabled={rechecking} />
      </>
    );
  const locked = rechecking || editor.locked;
  const alert =
    error ??
    (sendIssue === 'expired' && savingChoice
      ? 'Your message was not sent. Check the model.'
      : undefined);
  const feedback = (
    <div className="agent-settings__status">
      {(permissionChanged || (automatic && !draft?.model.trim())) && !intent && !pending ? (
        <AsyncStatus as="p" live="polite">
          {draft?.model === ''
            ? 'Choose a model to apply these settings.'
            : `Unapplied changes to ${changedFields.map((field) => settingsFieldLabels[field]).join(', ')}.`}
        </AsyncStatus>
      ) : null}
      {editor.pending && !alert ? (
        <AsyncStatus as="p" live="polite">
          Waiting for settings to be confirmed.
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
      {intent && !viewerId && (intent.phase === 'uncertain' || permissionChanged) ? (
        <AsyncStatus as="p" live="polite">
          {unconfirmedSettingsWarning()}
        </AsyncStatus>
      ) : null}
      {saved?.retained_choice_warning && !editor.pending ? (
        <AsyncStatus as="p" live="polite">
          {saved.retained_choice_warning === 'model_and_effort'
            ? 'This Agent could not use the saved model and reasoning effort. It runs with its original model. Choose another model, or restart the Agent to try again.'
            : 'This Agent could not use the saved reasoning effort. Choose another one, or restart the Agent to try again.'}
        </AsyncStatus>
      ) : null}
      {alert ? (
        <AsyncStatus as="p" live="assertive">
          {alert}
        </AsyncStatus>
      ) : sendIssue === 'changed' ? (
        <AsyncStatus as="p" live="assertive">
          Your message was not sent. Check the model and send again.
        </AsyncStatus>
      ) : null}
      {alert && draft ? (
        <Button
          size="sm"
          icon={<IconRefreshOutline14 />}
          aria-label="Refresh current settings"
          title="Refresh current settings"
          disabled={rechecking || editor.busy || editor.waiting}
          onClick={editor.refresh}
        />
      ) : null}
      <Presence>
        {confirmed ? (
          <AsyncStatus as="p" live="polite">
            Settings applied to this Agent.
          </AsyncStatus>
        ) : null}
      </Presence>
      {draft &&
      (permissionChanged ||
        intent?.phase === 'uncertain' ||
        (automatic && !choice && !intent && !pending)) ? (
        <Button
          size="sm"
          placement="agent-settings__apply"
          disabled={
            !editor.canApply ||
            busy ||
            !runtimeReady ||
            modelChangeUnverified ||
            (choice !== undefined && !intent) ||
            !draft.model.trim() ||
            (!intent && !changed)
          }
          onClick={() => void update()}
        >
          {pending
            ? 'Applying settings…'
            : intent || !permissionChanged
              ? 'Retry settings update'
              : 'Apply settings'}
        </Button>
      ) : !draft && error ? (
        <Button
          size="sm"
          placement="agent-settings__apply"
          disabled={rechecking || editor.busy || editor.waiting}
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
            open={modelOpen && !rechecking}
            onOpenChange={setModelOpen}
            value={!sendUsesChoice && !modelOpen ? saved : draft}
            saved={saved}
            models={models}
            modelsLoading={modelsLoading}
            modelsError={modelsError}
            onRetryModels={retryModels}
            disabled={rechecking || (locked && !pending)}
            onChange={({ model, reasoning_effort }) => {
              setManual(false);
              setSendIssue(undefined);
              setChoice({ model, reasoning_effort });
            }}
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
      <ComposerUsage usage={usage} disabled={rechecking} />
      {statusSlot ? createPortal(feedback, statusSlot) : feedback}
    </>
  );
}
