import { answerContext, type AnswerContext } from '@cma/client';

export interface LegacySuggestionRecord {
  readonly key: string;
  readonly input: string;
  readonly answerContext: AnswerContext;
  readonly state: 'pending' | 'accepted';
  readonly receipt: { readonly runId: string } | null;
}

/** What a version before `savedMessages` left about an answer on the older protocol. */
export function readSuggestion(
  storage: Pick<Storage, 'getItem'>,
  key: string,
): LegacySuggestionRecord | null {
  const source = storage.getItem(key);
  if (source === null) return null;
  const value: unknown = JSON.parse(source);
  if (value === null) return null;
  if (typeof value !== 'object' || Array.isArray(value))
    throw new Error('Pending suggestion is invalid.');
  const row = value as Record<string, unknown>;
  if (
    Object.keys(row).length !== 5 ||
    typeof row.key !== 'string' ||
    !/^[A-Za-z0-9-]{1,128}$/.test(row.key) ||
    typeof row.input !== 'string' ||
    !row.input.trim() ||
    new TextEncoder().encode(row.input).length > 256 * 1024 ||
    !['pending', 'accepted'].includes(String(row.state))
  )
    throw new Error('Pending suggestion is invalid.');
  const scope = answerContext(row.answerContext);
  if (row.state === 'pending' && row.receipt === null)
    return {
      key: row.key,
      input: row.input,
      answerContext: scope,
      state: 'pending',
      receipt: null,
    };
  const receipt = row.receipt as { runId?: unknown } | null;
  if (
    row.state !== 'accepted' ||
    !receipt ||
    Object.keys(receipt).length !== 1 ||
    typeof receipt.runId !== 'string' ||
    !/^\d+$/.test(receipt.runId)
  )
    throw new Error('Pending suggestion receipt is invalid.');
  return {
    key: row.key,
    input: row.input,
    answerContext: scope,
    state: 'accepted',
    receipt: { runId: receipt.runId },
  };
}
