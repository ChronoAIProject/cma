import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { ApiError, type EffectiveAccess, type SharedAgent as SharedAgentDetail } from '@cma/client';
import type { CmaWebClient } from '../api/client';
import { CommandKeys } from '../api/client';
import type { ResourceViewsClient } from './client';
import { observedAccess } from '../auth/accessPolicy';
import { useConcurrentCommands } from '../data/command';
import { useSharedAgentHistory, useSharedAgentReplayRecovery } from '../data/resourceDetails';
import {
  hydrateSharedAgent,
  loadSharedAgentHead,
  loadSharedAgentTranscript,
  sharedAgentAuthority,
  SharedAgentAccessChangedError,
} from './loadSharedAgent';
import { MessageStream } from '../agent/MessageStream';
import timeline from '../agent/TurnLayout.module.css';
import { Composer } from '../agent/Composer';
import { composer, InputMessages, readyStop, stopUnavailable, type StopState } from '../agent';
import { ComposerUsage } from '../agent/ComposerUsage';
import { composerUsage } from '../agent/usage';
import { conversationFromTranscript, type ConversationState } from '../agent/conversation';
import { HydrationEvents } from '../agent/mergeHydration';
import { useAgentProvenance, creationLabel } from '../agent/provenance';
import { Button } from '../ui/Button';
import { AgentHeader } from '../agent/AgentHeader';
import type { AgentComputerObservation } from '../agent/environment/observation';
import { useDocumentTitle } from '../ui/useDocumentTitle';
import { Alert } from '../ui/Alert';
import { SessionSettings, useSettingsBeforeSend } from '../agent/SessionSettings';
import { settingsApplyBlock } from '../agent/settingsApplyBlock';
import { agentInitialized } from '../agent/modelReadiness';
import type { UploadAttachment } from '../agent/attachments';
import type { ApprovalDecision } from '../agent/controller';
import { agentDisplayTitle } from '../agent/presentation';
import { usePreparedPress } from '../agent/usePreparedPress';
import '../agent/Agent.css';
import { ArtifactButton } from './ArtifactButton';
import type { ArtifactPublicationScope } from './artifactRecovery';
import { ChannelUsage } from './ChannelUsage';
import { ResourceAccessDetails } from './ResourceAccessSummary';
import { useSharedAgentInput } from './useSharedAgentInput';
import './AgentShareLinks.css';

const sendingStop: StopState = { phase: 'sending', withMessage: false };

interface Props {
  readonly authEpoch?: number;
  readonly viewerId?: string;
  readonly computerObservation?: AgentComputerObservation;
  readonly client: ResourceViewsClient;
  readonly web: CmaWebClient;
  readonly detail: SharedAgentDetail;
  readonly onAccessChanged: () => void;
  readonly access?: EffectiveAccess;
  readonly publicationScope?: ArtifactPublicationScope;
  readonly onOpenFiles?: (opener: HTMLButtonElement) => void;
}

export function SharedAgent({
  viewerId,
  client,
  web,
  detail,
  onAccessChanged,
  computerObservation,
  access,
  publicationScope,
  onOpenFiles,
}: Props) {
  const agentId = detail.id;
  const history = useSharedAgentHistory(client, agentId, onAccessChanged);
  const { reload } = history;
  const scheduleRecovery = useSharedAgentReplayRecovery(web, client, agentId, viewerId);
  const proof = history.state.status === 'ready' ? history.state.value : undefined;
  const [refused, setRefused] = useState<{ access?: EffectiveAccess; ready?: typeof proof }>();
  const withdrawn =
    refused !== undefined &&
    refused.access === access &&
    (access !== undefined || proof === undefined || refused.ready === proof);
  const title = withdrawn ? 'Opening Agent' : agentDisplayTitle(detail);
  useDocumentTitle(title, 'task');
  const historyGate = observedAccess(history.state, history.refreshing);
  const refreshAccess = useCallback(() => {
    reload();
    onAccessChanged();
  }, [reload, onAccessChanged]);
  const ready = withdrawn ? undefined : proof;
  const shownAccess = withdrawn ? undefined : access;
  const accessRef = useRef({ ready, access });
  useLayoutEffect(() => {
    accessRef.current = { ready, access };
  }, [ready, access]);
  // Renewing unchanged access must not replace rich history or restart a healthy stream.
  const authority = ready === undefined ? undefined : sharedAgentAuthority(ready.access);
  const basis = useMemo(
    () => (authority === undefined ? undefined : { web, client, agentId, authority }),
    [web, client, agentId, authority],
  );
  const [live, setLive] = useState<{
    readonly basis: typeof basis;
    readonly conversation: ConversationState;
    readonly historyLoaded: boolean;
  }>();
  const [hydrationRevision, setHydrationRevision] = useState(0);
  const { beforeSend, registerBeforeSend } = useSettingsBeforeSend();
  const conversation = basis !== undefined && live?.basis === basis ? live.conversation : undefined;
  const observedLoaded = live?.basis === basis && live?.historyLoaded === true;
  const { toolCalls, activeRunId } = conversation ?? {};
  useLayoutEffect(() => {
    computerObservation?.publish(toolCalls, activeRunId, observedLoaded);
    return () => computerObservation?.publish(undefined);
  }, [computerObservation, toolCalls, activeRunId, observedLoaded]);
  const [historyError, setHistoryError] = useState<{
    readonly basis: typeof basis;
    readonly revision: number;
    readonly message: string;
  }>();
  const liveRef = useRef(live);
  const startCommand = useConcurrentCommands();
  const [command, setCommand] = useState<{ readonly signal: AbortSignal }>();
  const busy = command !== undefined && !command.signal.aborted;
  const [error, setError] = useState<string>();
  const [keys] = useState(() => new CommandKeys());
  const [stoppingTurn, setStoppingTurn] = useState<string>();
  const surface = useRef<HTMLElement>(null);
  const mutation = useRef<{ cancel: () => void } | undefined>(undefined);
  const provenance = useAgentProvenance(agentId, shownAccess !== undefined || ready !== undefined);
  useEffect(() => {
    const { ready: authorization } = accessRef.current;
    if (!basis || !authorization) return;
    const stream = new AbortController();
    let retry: (() => void) | undefined;
    let buffering = true;
    let historyLoaded = false;
    let conversation =
      liveRef.current?.basis === basis
        ? liveRef.current.conversation
        : conversationFromTranscript({ agentId, turns: [], throughSeq: 0 });
    const buffered = new HydrationEvents();
    let replayStarted = false;
    let liveBaseline = 0;
    const publish = () => {
      liveRef.current = { basis, conversation, historyLoaded };
      setLive(liveRef.current);
    };
    const accessFailure = (cause: unknown) =>
      cause instanceof SharedAgentAccessChangedError ||
      (cause instanceof ApiError && [401, 403, 404, 409].includes(cause.status));
    const withdraw = () => {
      stream.abort();
      setRefused(accessRef.current);
      onAccessChanged();
    };
    const failHistory = (cause: unknown, message: string) => {
      if (stream.signal.aborted) return;
      buffering = false;
      buffered.discardBuffered();
      if (accessFailure(cause)) withdraw();
      else setHistoryError({ basis, revision: hydrationRevision, message });
    };
    const replay = async () => {
      if (stream.signal.aborted || replayStarted) return;
      replayStarted = true;
      buffered.replayFrom(conversation.cursor);
      try {
        stream.signal.throwIfAborted();
        await web.replayAgent(agentId, {
          after: conversation.cursor,
          signal: stream.signal,
          onEvent: (event) => {
            if (stream.signal.aborted) return;
            conversation = buffered.apply(conversation, event, agentId, buffering);
            publish();
          },
        });
      } catch (cause) {
        if (stream.signal.aborted) return;
        if (accessFailure(cause)) {
          withdraw();
          return;
        }
      }
      // A durable message can span several replay frames with the same cursor.
      // Refresh its snapshot after disconnect instead of skipping a partially
      // delivered message by reconnecting after the last frame's cursor.
      if (stream.signal.aborted) return;
      retry = scheduleRecovery(basis.authority, hydrationRevision, () =>
        setHydrationRevision((revision) => revision + 1),
      );
    };
    void loadSharedAgentHead(client, authorization, stream.signal)
      .then((head) => {
        if (stream.signal.aborted || replayStarted || head === undefined) return;
        liveBaseline = Number(head.through_cursor.split('.').at(-1));
        if (head.active_turn !== null) {
          conversation = buffered.apply(
            conversation,
            {
              type: 'RUN_STARTED',
              threadId: agentId,
              runId: String(head.active_turn.sequence),
              cursor: head.active_turn.sequence,
              timestamp: head.active_turn.appended_at,
            },
            agentId,
            true,
          );
        } else {
          conversation = buffered.apply(
            conversation,
            { type: 'RUN_FINISHED', threadId: agentId, runId: '', cursor: liveBaseline },
            agentId,
            true,
          );
        }
        // The SDK validates this public cursor; it starts only the live tail and
        // never acknowledges or skips the independent historical page reads.
        conversation = { ...conversation, cursor: liveBaseline };
        publish();
        void replay();
      })
      .catch((cause: unknown) => {
        if (!stream.signal.aborted && accessFailure(cause)) withdraw();
        // Older clients or a temporary head outage retain transcript-first replay.
      });
    void loadSharedAgentTranscript(web, client, authorization, stream.signal)
      .then(({ value: snapshot }) => {
        if (stream.signal.aborted) return;
        conversation = buffered.merge(snapshot.conversation, agentId, false);
        publish();
        // Either the bounded head or transcript starts replay. Rich history is bounded
        // to that exact snapshot; replay its buffered new frames once onto the
        // rebuilt state so late history cannot replace newer messages or controls.
        void replay();
        void hydrateSharedAgent(
          web,
          client,
          snapshot,
          stream.signal,
          Math.max(snapshot.conversation.cursor, liveBaseline),
        )
          .then((rebuilt) => {
            if (stream.signal.aborted) return;
            conversation = buffered.merge(rebuilt, agentId, true);
            buffering = false;
            historyLoaded = true;
            publish();
          })
          .catch((cause: unknown) =>
            failHistory(
              cause,
              'Conversation activity could not be loaded. Your recorded messages are shown.',
            ),
          );
      })
      .catch((cause: unknown) =>
        failHistory(
          cause,
          'Conversation history could not be loaded. Retry to show recorded messages.',
        ),
      );
    return () => {
      stream.abort();
      retry?.();
      mutation.current?.cancel();
      mutation.current = undefined;
    };
  }, [web, client, agentId, basis, onAccessChanged, hydrationRevision, scheduleRecovery]);

  const can = (capability: string) => ready?.access.capabilities.includes(capability) === true;
  const requireCapability = async (capability: string, signal?: AbortSignal) => {
    const current = await client.resourceAccess.effective('agent', agentId, { signal });
    signal?.throwIfAborted();
    if (sharedAgentAuthority(current) === authority && current.capabilities.includes(capability))
      return;
    onAccessChanged();
    throw new Error('Current access does not permit this action.');
  };
  const mayAttach = can('operate_agent') && web.uploadAgentAttachment !== undefined;
  const message = useSharedAgentInput(
    {
      web,
      client,
      agentId,
      viewerId,
      requireAccess: () => requireCapability('interact'),
      onAccessDoubt: onAccessChanged,
    },
    ready && { proof: ready, mayWrite: can('interact'), mayAttach },
    conversation,
  );
  const sending = composer(message.messages);
  const { preparing, waiting, press } = usePreparedPress(can('interact') && sending.canSend);
  const authorizeSettings = async (signal: AbortSignal) => {
    if (ready === undefined) throw new Error('Current Agent access is unavailable.');
    try {
      const current = await client.resourceAccess.effective('agent', agentId, { signal });
      signal.throwIfAborted();
      if (
        sharedAgentAuthority(current) !== authority ||
        !current.capabilities.includes('operate_agent')
      )
        throw new Error('Your access no longer permits changing Agent settings.');
    } catch (cause) {
      if (!signal.aborted) refreshAccess();
      throw cause;
    }
  };
  const uploadAttachment: UploadAttachment | undefined = !mayAttach
    ? undefined
    : async (file, options) => {
        const access = await client.resourceAccess.effective('agent', agentId, options);
        options?.signal?.throwIfAborted();
        if (
          sharedAgentAuthority(access) !== authority ||
          !access.capabilities.includes('operate_agent')
        ) {
          onAccessChanged();
          throw new Error('Your access no longer permits uploading files.');
        }
        return web.uploadAgentAttachment!(agentId, file, options);
      };
  const run = async (
    capability: string,
    logicalKey: string,
    action: (signal: AbortSignal, idempotencyKey: string) => Promise<unknown>,
  ) => {
    if (mutation.current !== undefined || !can(capability)) return;
    const request = startCommand(async (signal) => {
      await requireCapability(capability, signal);
      return action(signal, keys.for(logicalKey));
    });
    mutation.current = request;
    setCommand(request);
    setError(undefined);
    try {
      const result = await request.result;
      if (request.signal.aborted) return;
      keys.settle(logicalKey);
      return result;
    } catch (caught) {
      if (!request.signal.aborted) {
        setError('The action didn’t complete. Refresh the conversation to check its status.');
        if (caught instanceof ApiError && [401, 403, 404, 409, 503].includes(caught.status))
          onAccessChanged();
      }
      return undefined;
    } finally {
      if (mutation.current === request) mutation.current = undefined;
      if (!request.signal.aborted) setCommand(undefined);
    }
  };
  const approve = (id: string, decision: ApprovalDecision) => {
    void run('resolve_approval', `approval:${id}:${decision}`, (signal, idempotencyKey) =>
      client.agents.answerApproval(agentId, id, { decision }, { signal, idempotencyKey }),
    );
  };
  const status =
    conversation?.agentStatus !== undefined &&
    conversation.agentStatusAt !== undefined &&
    Date.parse(conversation.agentStatusAt) > Date.parse(detail.updated_at)
      ? conversation.agentStatus
      : detail.status;
  const sentMessages = (
    <InputMessages
      placement={timeline.messagesPlacement}
      input={message.messages}
      box={can('interact') ? (message.boxInUse ? 'in-use' : 'empty') : 'none'}
      onAction={message.act}
      find={(place) =>
        surface.current?.querySelector<HTMLElement>(
          // Without a conversation to go to, the focus goes to the box.
          `${place === 'conversation' ? '[data-conversation], ' : ''}.agent-composer textarea`,
        )
      }
    />
  );
  return (
    <section className={`agent-surface ${timeline.conversation}`} ref={surface}>
      <AgentHeader
        title={title}
        status={status}
        accessUncertain={withdrawn}
        readOnly={
          ready !== undefined && !['interact', 'operate_agent', 'resolve_approval'].some(can)
        }
        onOpenFiles={shownAccess?.capabilities.includes('view_files') ? onOpenFiles : undefined}
        menu={
          withdrawn
            ? []
            : [{ type: 'label', id: 'creation-origin', text: creationLabel(provenance) }]
        }
      />
      <div className="agent-surface__alerts">
        {shownAccess ? (
          <section className="shared-agent__attribution" aria-label="Shared Agent access">
            {shownAccess.shared_by ? (
              <span role="note">
                Shared by {shownAccess.shared_by.display_name?.trim() || 'the Agent owner'} ·{' '}
                {shownAccess.capabilities.includes('operate_agent')
                  ? 'View and write access'
                  : 'View-only access'}
              </span>
            ) : null}
            <ResourceAccessDetails client={client} access={shownAccess} />
            <span>Your messages are attributed to you.</span>
            <span>{creationLabel(provenance)}</span>
            <span>Model: {detail.model ?? 'Provider default'}</span>
            <span>
              Created{' '}
              <time dateTime={detail.created_at}>
                {new Date(detail.created_at).toLocaleString()}
              </time>
            </span>
            <ChannelUsage client={client} id={agentId} />
            {shownAccess.capabilities.includes('view_artifacts') ? (
              <ArtifactButton client={client} id={agentId} publicationScope={publicationScope} />
            ) : null}
          </section>
        ) : null}
        <Button size="sm" onClick={refreshAccess} aria-busy={historyGate.state === 'checking'}>
          Refresh access
        </Button>
        {!historyGate.canRead && historyGate.state !== 'checking' ? (
          <Alert tone="error" actions={<Button onClick={refreshAccess}>Check access again</Button>}>
            Agent access could not be verified.
          </Alert>
        ) : null}
        {historyError?.basis === basis && historyError?.revision === hydrationRevision ? (
          <Alert
            tone="error"
            actions={
              <Button onClick={() => setHydrationRevision((revision) => revision + 1)}>
                Retry conversation activity
              </Button>
            }
          >
            {historyError.message}
          </Alert>
        ) : null}
        {[error, message.error].map((text) =>
          withdrawn || text === undefined ? null : (
            <Alert key={text} tone="error">
              {text}
            </Alert>
          ),
        )}
      </div>
      <div className={timeline.viewport}>
        {conversation === undefined ? null : (
          <MessageStream
            retainedOutput={
              viewerId && basis ? { client: web, agentId, viewerId, authority: basis } : undefined
            }
            deliverables={
              web.deliverables && viewerId && basis
                ? { agentId, viewerId, client: web.deliverables, authority: basis }
                : undefined
            }
            media={
              web.files && can('view_files')
                ? {
                    agentId,
                    files: web.files,
                    workingDirectory: conversation.runtimeMetadata?.workingDirectory,
                  }
                : undefined
            }
            scrollName="Conversation"
            unknownUserName="Participant"
            emptyMessage="No messages yet."
            conversation={conversation}
            turnAvailability={
              !['ready', 'working', 'waiting_approval'].includes(status) || historyError
                ? 'covered'
                : observedLoaded
                  ? 'available'
                  : 'unconfirmed'
            }
            approvalBusy={busy}
            approvalReadOnly={!can('resolve_approval')}
            arrivalsEnabled={ready !== undefined}
            onApproval={approve}
          />
        )}
      </div>
      {ready === undefined ? null : can('interact') ? (
        <div
          className={`agent-surface__input ${timeline.inputStack}`}
          onFocus={({ target, currentTarget }) => {
            // In a low window this area scrolls. Whoever writes sees the box with all its buttons.
            // It must not move for a button, which could be gone before it is released.
            if (target.matches('.agent-composer textarea')) currentTarget.scrollTop = 0;
          }}
        >
          {sentMessages}
          <Composer
            draft={message.draft}
            settings={
              can('operate_agent')
                ? (statusSlot) => (
                    <SessionSettings
                      beforeSend={registerBeforeSend}
                      statusSlot={statusSlot}
                      usage={composerUsage(conversation)}
                      agentId={agentId}
                      viewerId={viewerId}
                      active
                      runtimeReady={agentInitialized(status, detail.ready_at)}
                      applyBlockedBy={settingsApplyBlock(status, !!conversation?.activeRunId, busy)}
                      authorizeUpdate={authorizeSettings}
                    />
                  )
                : () => <ComposerUsage usage={composerUsage(conversation)} />
            }
            uploadAttachment={uploadAttachment}
            status={status}
            running={conversation?.activeRunId !== undefined}
            queueWhileRunning
            busy={busy || sending.because === 'under-way'}
            sending={preparing || sending.because === 'under-way'}
            waiting={message.foreign ? { ...waiting, notSent: undefined } : waiting}
            stop={
              activeRunId === undefined
                ? stopUnavailable('idle')
                : activeRunId === stoppingTurn
                  ? sendingStop
                  : readyStop
            }
            inputAvailability={{ allowed: sending.because !== 'wait', notice: sending.text }}
            onSend={(text, pressed) =>
              press(
                // The wait for the settings is of this moment, so it starts within the press.
                [...(beforeSend ? [beforeSend] : []), ...message.begin()],
                () => message.send(text, pressed.saved),
                pressed,
              )
            }
            onStop={async () => {
              setStoppingTurn(activeRunId);
              await run('interact', 'interrupt', (signal, idempotencyKey) =>
                client.agents.interrupt(agentId, { signal, idempotencyKey }),
              );
              setStoppingTurn(undefined);
            }}
          />
        </div>
      ) : (
        <div className={`agent-surface__input ${timeline.inputStack}`}>
          {sentMessages}
          <div className={`agent-composer ${timeline.composer}`}>
            <p className="agent-composer__notice">
              You can view this Agent. Your current access does not allow interaction.
            </p>
          </div>
        </div>
      )}
    </section>
  );
}
