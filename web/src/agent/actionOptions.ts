import { useLayoutEffect, useMemo, useRef } from 'react';
import type { AnswerContext } from '@cma/client';
import type { ConversationState } from './model';
import type { Dispatch, RefObject, SetStateAction } from 'react';
import type { CmaWebClient, CommandKeys } from '../api/client';
import type { AgentLiveEvent } from '../api/types';
import type { AgentCommand, AgentResourceState } from './controllerTypes';
import type { LiveAgent } from './live';
import type { AgentV2Session } from './transport/client';
import type { SandboxInputAvailability } from './sandboxInput';
import type { SetActionError } from './actionError';

export interface AgentActionOptions {
  readonly agentId?: string;
  readonly client: CmaWebClient;
  readonly historyIncomplete: boolean;
  readonly commandsBlocked: boolean;
  readonly activeTurn: boolean;
  readonly inputAvailability: { readonly allowed: boolean };
  readonly requireInputProof?: boolean;
  readonly verifyInput?: (signal: AbortSignal) => Promise<SandboxInputAvailability>;
  readonly actionAbortRef: RefObject<AbortController | undefined>;
  readonly actionKindRef: RefObject<AgentCommand | undefined>;
  readonly replayAbortRef: RefObject<AbortController | undefined>;
  readonly live: LiveAgent;
  /** What the person saw when they pressed. `stateRef` has what is current. */
  readonly displayed: AgentResourceState;
  readonly stateRef: RefObject<AgentResourceState>;
  readonly keys: CommandKeys;
  readonly v2?: AgentV2Session;
  readonly setPending: Dispatch<SetStateAction<AgentCommand | undefined>>;
  readonly setActionError: SetActionError;
  readonly setReplayRevision: Dispatch<SetStateAction<number>>;
  readonly setRequestRevision: Dispatch<SetStateAction<number>>;
  readonly applyLive: (event: AgentLiveEvent) => void;
  readonly reload: () => void;
  readonly errorMessage: (error: unknown) => string;
  readonly onIdentityChange: (error: unknown) => boolean;
  readonly options: {
    readonly viewerId?: string;
    readonly authEpoch?: number;
    readonly onHierarchyChange?: () => void;
  };
}

/**
 * Takes the Agent's one place for an action. `isCurrent` tells whether this action still has it.
 * `release` gives it back, or answers false if another action has taken it since.
 */
export function startAction(
  slot: Pick<
    AgentActionOptions,
    'actionAbortRef' | 'actionKindRef' | 'setPending' | 'setActionError'
  >,
  kind: AgentCommand,
) {
  const { actionAbortRef, actionKindRef, setPending, setActionError } = slot;
  const controller = new AbortController();
  actionAbortRef.current = controller;
  actionKindRef.current = kind;
  setPending(kind);
  setActionError(undefined);
  const isCurrent = () => actionAbortRef.current === controller;
  const release = () => {
    if (!isCurrent()) return false;
    actionAbortRef.current = undefined;
    actionKindRef.current = undefined;
    setPending(undefined);
    return true;
  };
  return { controller, isCurrent, release };
}

export async function requireInputAvailability(
  verify: AgentActionOptions['verifyInput'],
  signal: AbortSignal,
  session: AgentV2Session | undefined,
  legacy: ReturnType<NonNullable<CmaWebClient['agentTransport']>['legacySession']>,
  proofPolicy: 'new-input' | 'required' = 'new-input',
) {
  const retained =
    proofPolicy === 'new-input' &&
    (session?.journal.read()?.state === 'pending' ||
      legacy?.journal.legacySuggestion.read()?.state === 'pending');
  const proof = retained ? undefined : await verify?.(signal);
  signal.throwIfAborted();
  if (proof && !proof.allowed) throw new Error(proof.notice ?? 'Sandbox status is unavailable.');
  return proof?.onPausedDispatch;
}

export function matchesCurrentAnswer(conversation: ConversationState, context: AnswerContext) {
  const answer = conversation.messages.at(-1);
  return (
    !conversation.activeRunId &&
    answer?.finalAnswer === true &&
    answer.sequence === context.answer_sequence &&
    answer.runId === String(context.turn_sequence) &&
    conversation.latestTurnId === answer.runId
  );
}

export function useAgentActionContext(
  agentId: string | undefined,
  client: CmaWebClient,
  viewerId: string | undefined,
  authEpoch: number | undefined,
  allowed: boolean,
  commandsBlocked: boolean,
) {
  const scope = useMemo(
    () => ({ agentId, client, viewerId, authEpoch }),
    [agentId, client, viewerId, authEpoch],
  );
  const context = useMemo(() => ({ scope, allowed }), [scope, allowed]);
  // Revoking controls must not invalidate an ordinary send's in-flight receipt.
  const currentCommandsBlocked = useRef(commandsBlocked);
  useLayoutEffect(() => {
    currentCommandsBlocked.current = commandsBlocked;
  }, [commandsBlocked]);
  const currentContext = useRef<typeof context | undefined>(undefined);
  useLayoutEffect(() => {
    currentContext.current = context;
    return () => {
      currentContext.current = undefined;
    };
  }, [context]);
  return { context, currentContext, currentCommandsBlocked };
}
