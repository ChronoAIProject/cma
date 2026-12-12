import { ApiError } from '@cma/client';
import type { InputRecord } from './journalRecord';

export function unsupportedTurnCondition(error: unknown): boolean {
  return (
    error instanceof ApiError &&
    error.status === 422 &&
    error.code === 'responses_field_unsupported' &&
    error.extensions.param === 'after_turn_sequence'
  );
}

export function responseBody(input: InputRecord) {
  return {
    input: input.input,
    stream: true as const,
    ...(input.afterTurnSequence === undefined
      ? {}
      : { after_turn_sequence: input.afterTurnSequence }),
    ...(input.answerContext ? { answer_context: input.answerContext } : {}),
  };
}

export function sameInput(current: InputRecord | null, expected: InputRecord): boolean {
  return (
    current?.key === expected.key &&
    JSON.stringify(responseBody(current)) === JSON.stringify(responseBody(expected))
  );
}

/** The storage key includes the owner, Agent and sign-in epoch. */
export function inputRefusalJournal(
  storage: Pick<Storage, 'getItem' | 'setItem' | 'removeItem'>,
  key: string,
  readInput: () => InputRecord | null,
) {
  const cooldownKey = `${key}:retry-at`;
  const evidence = (input: InputRecord, aborted?: true) =>
    JSON.stringify({ key: input.key, body: responseBody(input), aborted });
  const pending = (input: InputRecord) => {
    const current = readInput();
    return current?.state === 'pending' && sameInput(current, input);
  };
  const matches = (input: InputRecord, aborted?: true) =>
    pending(input) && storage.getItem(key) === evidence(input, aborted);
  const remember = (input: InputRecord, retryAfterMs?: number, aborted?: true) => {
    if (!pending(input)) return false;
    // Persist the deadline before evidence can authorize release or replay.
    if (retryAfterMs !== undefined) storage.setItem(cooldownKey, String(Date.now() + retryAfterMs));
    storage.setItem(key, evidence(input, aborted));
    return true;
  };

  return {
    remember,
    matches,
    rememberAborted(input: InputRecord, retryAfterMs?: number) {
      remember(input, retryAfterMs, true);
    },
    canRetryAborted(input: InputRecord) {
      return matches(input, true);
    },
    consumeAborted(input: InputRecord) {
      if (!matches(input, true)) return false;
      // Spending the proof before dispatch keeps a lost retry in receipt-only recovery.
      storage.removeItem(key);
      return true;
    },
    clear(input: InputRecord) {
      readInput();
      // The settled input's evidence is already unusable even if cleanup fails.
      try {
        const current = storage.getItem(key);
        if (current === evidence(input) || current === evidence(input, true))
          storage.removeItem(key);
      } catch {
        /* Keep the durable settlement. */
      }
    },
    retryAt() {
      readInput();
      const deadline = Number(storage.getItem(cooldownKey));
      return Number.isSafeInteger(deadline) && deadline > Date.now() ? deadline : undefined;
    },
  };
}
