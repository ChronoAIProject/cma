/**
 * The way of an edit or a removal of a waiting message to the server. Its request names the
 * revision of the message, so it applies once, however often it arrives. That is why repeating it
 * needs no question before.
 */
import { ApiError } from '@cma/client';
import { commandAnswer, type CommandAnswer } from '../../vocabulary/commandAnswer';
import { messageError } from '../controllerError';
import { isIdentityChanged } from '../transport/identity';
import type { ChangeResult, InputEvent, QueueChange } from './input';
import { stated, type InputOwner, type InputServer } from './inputDelivery';
import { requireLength } from './messageLength';

export interface ChangeServer extends Pick<InputServer, 'check' | 'requireAccess'> {
  /**
   * Makes one request, the identical one for the same change every time. Gives the revision that
   * the message has after an edit.
   */
  readonly change: (change: QueueChange) => Promise<number | undefined>;
}

const tooLate = new Set(['queued_input_not_admitted', 'queued_response_cancellation_not_admitted']);

type Changed = Omit<Extract<InputEvent, { type: 'changed' }>, 'type'>;

/**
 * Without a text it removes the message. Gives nothing if the press was not taken, and fails if the
 * text is too long or the browser cannot save it. Then the text stays where it is written. From
 * then on it stands at its message, also if it never leaves the page: a reload cuts off the check
 * before it, and the saved edit is the only copy that a reload keeps.
 */
export function changeMessage(owner: InputOwner, server: ChangeServer, changed: Changed) {
  if (changed.text !== undefined) requireLength(changed.text);
  if (!owner.request({ type: 'changed', ...changed })) return undefined;
  return submit(owner, server, changed.key);
}

/**
 * For a person. Without an answer the identical request goes out once more. An edit that was
 * refused for another reason than its message becomes a new one, under `nextKey`.
 */
export async function repeatChange(
  owner: InputOwner,
  server: ChangeServer,
  key: string,
  nextKey: string,
) {
  const { commandId, text, anew } = owner.state().changes.find((row) => row.key === key) ?? {};
  if (anew && commandId !== undefined) {
    if (owner.request({ type: 'changed', key: nextKey, commandId, text }))
      await submit(owner, server, nextKey);
  } else if (owner.request({ type: 'change-repeated', key }))
    await submit(owner, server, key, 'unanswered');
}

async function submit(
  owner: InputOwner,
  server: ChangeServer,
  key: string,
  earlier: 'none' | 'unanswered' = 'none',
) {
  const change = owner.state().changes.find((row) => row.key === key);
  if (!change) return;
  let sent = false;
  let result: ChangeResult;
  try {
    await server.requireAccess?.();
    await server.check();
    sent = true;
    result = { state: 'applied', revision: await server.change(change) };
  } catch (error) {
    if (isIdentityChanged(error)) return owner.accountChanged();
    const notSent = earlier === 'none' ? 'refused' : 'uncertain';
    const answer = sent ? commandAnswer(error, earlier) : notSent;
    result = failed(error, answer, change);
  }
  owner.report({ type: 'change-answered', key, result });
}

const TEXT_REFUSED = 'The Agent can’t take this text. It may be too long.';
/** For a code that this page does not know. */
const CHANGE_REFUSED = 'CMA didn’t take this change. Check the message, then try again.';
/** The only answers that are about the text. The same text can go out again after any other one. */
const isAboutText = ({ status, code }: ApiError) =>
  status === 413 || code === 'invalid_queued_input_request';

function failed(error: unknown, answer: CommandAnswer, { text }: QueueChange): ChangeResult {
  const answered = error instanceof ApiError ? error : undefined;
  const known = answered && stated(answered);
  switch (answer) {
    case 'refused': {
      // The message has changed or does not wait any more. The list has its own sentence for that.
      if (tooLate.has(answered?.code ?? '')) return { state: 'refused' };
      const { reason, retryAt } = known ?? { reason: messageError(error), retryAt: undefined };
      if (text !== undefined && answered && isAboutText(answered))
        return { state: 'refused', reason: reason ?? TEXT_REFUSED };
      const refused = { state: 'refused', reason: reason ?? CHANGE_REFUSED, retryAt } as const;
      return text === undefined ? refused : { ...refused, anew: true };
    }
    case 'uncertain':
      return { state: 'unconfirmed', ...known };
    case 'key-taken':
      return { state: 'unknown' };
  }
}
