import { useContext, useLayoutEffect, useMemo, useRef } from 'react';
import { FundingDispatchDenied } from '../data/fundingDispatchDenied';
import { SandboxFundingContext } from '../data/sandboxStanding';
import { useFundingDispatchGuard } from '../data/useFundingDispatchGuard';
import { MESSAGE_NOT_SENT, messageError } from './controllerError';
import { matchesCurrentAnswer } from './actionOptions';
import type { AgentResourceState } from './controllerTypes';
import {
  MessageTooLongError,
  NOTHING_REPEATED,
  RECORD_UNREADABLE,
  RECORD_UNSAVED,
  tooLongText,
  whyNotSent,
  type LiveAgent,
  type MessageAction,
  type MessageChange,
  type MessageRequest,
  type StopTarget,
} from './live';
import { followPausedSend } from './pausedSendObservation';
import type { SandboxInputAvailability } from './sandboxInput';

const ANSWER_CHANGED = 'This answer has changed. Use the latest answer or write a new message.';

/** What a person can do with messages. A press that cannot start says why at the top of the page. */
export interface MessageCommands {
  /**
   * Whether the press was taken. Then the text is saved and can leave the place where it was
   * written. `accepted` is called once the server has the message.
   */
  readonly send: (
    text: string,
    request?: MessageRequest,
    accepted?: (commandId: string) => void,
  ) => boolean;
  /** What a message has to ask for to interrupt this response. Nothing if that cannot be read. */
  readonly interruption: (target: StopTarget) => Promise<MessageRequest | undefined>;
  /** Ends with the answer. */
  readonly act: (id: string, action: MessageAction) => Promise<void>;
  /**
   * Edits a message that waits, or removes it if there is no text. Gives nothing if the press was
   * not taken, and otherwise ends with the answer.
   */
  readonly change: (commandId: string, change?: MessageChange) => Promise<void> | undefined;
  readonly repeatChange: (key: string) => Promise<void>;
  readonly discardChange: (key: string) => void;
  readonly readListAgain: () => void;
  /** The text of a message that was not sent goes back here. Gives what takes the box away. */
  readonly attachBox: (restore: (text: string) => boolean) => () => void;
  /** The box was emptied without sending. */
  readonly boxEmptied: () => void;
}

/** Opens the messages of the Agent for the page of its owner. */
export function useAgentMessages({
  live,
  state,
  suspended,
  inputAvailability,
  verifyInput,
  setActionError,
}: {
  readonly live: LiveAgent;
  readonly state: AgentResourceState;
  readonly suspended: boolean;
  readonly inputAvailability: SandboxInputAvailability;
  readonly verifyInput: (signal: AbortSignal) => Promise<SandboxInputAvailability>;
  readonly setActionError: (message: string | undefined) => void;
}): MessageCommands {
  const canSpend = useFundingDispatchGuard();
  const reportRefusal = useContext(SandboxFundingContext)?.reportRefusal;
  // The older protocol has no queue for what comes before the Agent is ready.
  const starting =
    state.status === 'ready' && state.detail.status === 'starting' && state.v2 === undefined;
  const latest = {
    closed: suspended || starting,
    allowed: inputAvailability.allowed,
    verifyInput,
    reportRefusal,
  };
  const page = useRef(latest);
  useLayoutEffect(() => {
    page.current = latest;
  });
  const box = useRef<(text: string) => boolean>(undefined);
  const blocked = suspended
    ? 'checking-access'
    : starting || !inputAvailability.allowed
      ? 'sandbox'
      : undefined;
  useLayoutEffect(() => live.block(blocked), [live, blocked]);
  useLayoutEffect(() => {
    const requireOpen = (signal: AbortSignal) => {
      signal.throwIfAborted();
      if (page.current.closed) throw new Error(MESSAGE_NOT_SENT);
    };
    return live.write({
      async requireAccess(signal) {
        requireOpen(signal);
        const proof = await page.current.verifyInput(signal);
        requireOpen(signal);
        // What the page has learned meanwhile is newer than the answer.
        if (!proof.allowed || !page.current.allowed)
          throw new Error(proof.notice ?? MESSAGE_NOT_SENT);
        if (!canSpend()) throw new FundingDispatchDenied();
        const attempt = proof.onPausedDispatch?.();
        if (attempt) followPausedSend(attempt, live, signal);
      },
      restore: (text) => box.current?.(text) ?? false,
      onError: (error) => page.current.reportRefusal?.(error),
      onRecordUnreadable: () => setActionError(RECORD_UNREADABLE),
      onRecordUnsaved: () => setActionError(RECORD_UNSAVED),
    });
  }, [live, canSpend, setActionError]);
  return useMemo(() => {
    const failed = (error: unknown, text: string) => {
      if (!live.identityChanged(error)) setActionError(text);
    };
    return {
      send(text, request, accepted) {
        const { state } = live.snapshot();
        if (
          request?.kind === 'answer' &&
          state.status === 'ready' &&
          !matchesCurrentAnswer(state.conversation, request.answer)
        ) {
          setActionError(ANSWER_CHANGED);
          return false;
        }
        try {
          const taken = live.messages?.send(text, request, accepted) ?? false;
          if (taken) setActionError(undefined);
          return taken;
        } catch (error) {
          const tooLong = error instanceof MessageTooLongError;
          failed(error, tooLong ? tooLongText(true) : whyNotSent(error));
          return false;
        }
      },
      async interruption(target) {
        try {
          return await live.interruption(target);
        } catch (error) {
          failed(error, messageError(error));
          return undefined;
        }
      },
      async act(id, action) {
        try {
          await live.messages?.act(id, action);
        } catch (error) {
          failed(error, NOTHING_REPEATED);
        }
      },
      change: (commandId, change) => live.messages?.change(commandId, change),
      repeatChange: async (key) => live.messages?.repeatChange(key),
      discardChange: (key) => live.messages?.discardChange(key),
      readListAgain: live.readListAgain,
      attachBox(restore) {
        box.current = restore;
        return () => {
          if (box.current === restore) box.current = undefined;
        };
      },
      boxEmptied: () => live.messages?.store.report({ type: 'emptied' }),
    };
  }, [live, setActionError]);
}
