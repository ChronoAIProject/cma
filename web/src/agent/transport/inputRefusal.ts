import type { InputRecord } from './journalRecord';

export function responseBody(input: InputRecord) {
  return {
    input: input.input,
    stream: true as const,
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
  const fundingKey = `${key}:funding`;
  const cooldownKey = `${key}:retry-at`;
  const evidence = (input: InputRecord, aborted?: true) =>
    JSON.stringify({ key: input.key, body: responseBody(input), aborted });
  const pending = (input: InputRecord) => {
    const current = readInput();
    return current?.state === 'pending' && sameInput(current, input);
  };
  const matches = (input: InputRecord, aborted?: true) =>
    pending(input) && storage.getItem(key) === evidence(input, aborted);

  const fundingRetryAt = (input: InputRecord) => {
    const raw = storage.getItem(fundingKey);
    if (raw === null) return undefined;
    let record: unknown;
    try {
      record = JSON.parse(raw);
    } catch {
      return undefined;
    }
    if (
      record !== null &&
      typeof record === 'object' &&
      'input' in record &&
      record.input === evidence(input) &&
      'after' in record &&
      typeof record.after === 'number' &&
      Number.isSafeInteger(record.after)
    )
      return record.after;
  };
  const canRetryFunding = (input: InputRecord) => {
    const after = fundingRetryAt(input);
    return pending(input) && after !== undefined && after <= Date.now();
  };

  return {
    remember(input: InputRecord, retryAfterMs?: number) {
      if (!pending(input)) return false;
      // Persist the deadline before evidence can authorize journal release.
      if (retryAfterMs !== undefined)
        storage.setItem(cooldownKey, String(Date.now() + retryAfterMs));
      storage.setItem(key, evidence(input));
      return true;
    },
    matches,
    rememberAborted(input: InputRecord) {
      if (pending(input)) storage.setItem(key, evidence(input, true));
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
    rememberFunding(input: InputRecord, delay: number) {
      if (pending(input))
        storage.setItem(
          fundingKey,
          JSON.stringify({ input: evidence(input), after: Date.now() + delay }),
        );
    },
    canRetryFunding,
    consumeFunding(input: InputRecord) {
      if (!canRetryFunding(input)) return false;
      storage.removeItem(fundingKey);
      return true;
    },
    clear(input: InputRecord) {
      readInput();
      // The settled input's evidence is already unusable even if cleanup fails.
      try {
        const current = storage.getItem(key);
        if (current === evidence(input) || current === evidence(input, true))
          storage.removeItem(key);
        if (fundingRetryAt(input) !== undefined) storage.removeItem(fundingKey);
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
