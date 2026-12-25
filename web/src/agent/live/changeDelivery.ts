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
 * text is too long, the browser cannot save it, or the edit never left the page. Then the text
 * stays where it is written.
 */
export function changeMessage(owner: InputOwner, server: ChangeServer, changed: Changed) {
  if (changed.text !== undefined) requireLength(changed.text);
  if (!owner.request({ type: 'changed', ...changed })) return undefined;
  return submit(owner, server, changed.key, changed.text === undefined ? 'none' : 'written');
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
      await submit(owner, server, nextKey, 'none');
  } else if (owner.request({ type: 'change-repeated', key }))
    await submit(owner, server, key, 'unanswered');
}

/** `written`: the text still stands in the editor, so an edit that never left goes back there. */
async function submit(
  owner: InputOwner,
  server: ChangeServer,
  key: string,
  earlier: 'none' | 'written' | 'unanswered',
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
    if (!sent && earlier === 'written') {
      owner.report({ type: 'change-answered', key, result: { state: 'withdrawn' } });
      // Its message has gone on meanwhile, so the text stands among those that came too late.
      if (owner.state().changes.some((row) => row.key === key)) return;
      throw new Error(messageError(error), { cause: error });
    }
    const unanswered = earlier === 'unanswered';
    const notSent = unanswered ? 'uncertain' : 'refused';
    const answer = sent ? commandAnswer(error, unanswered ? 'unanswered' : 'none') : notSent;
    result = failed(error, answer, change);
  }
  owner.report({ type: 'change-answered', key, result });
}

const TEXT_REFUSED = 'The Agent can’t take this text. It may be too long.';
/** The only answers that are about the text. The same text can go out again after any other one. */
const isAboutText = ({ status, code }: ApiError) =>
  status === 413 || code === 'invalid_queued_input_request';

function failed(error: unknown, answer: CommandAnswer, { text }: QueueChange): ChangeResult {
  const answered = error instanceof ApiError ? error : undefined;
  const known = answered && stated(answered);
  switch (answer) {
    case 'refused': {
      // The message has changed or does not wait any more. That needs no other reason.
      if (tooLate.has(answered?.code ?? '')) return { state: 'refused' };
      const { reason, retryAt } = known ?? { reason: messageError(error), retryAt: undefined };
      if (text === undefined) return { state: 'refused', reason, retryAt };
      return answered && isAboutText(answered)
        ? { state: 'refused', reason: reason ?? TEXT_REFUSED }
        : { state: 'refused', reason, retryAt, anew: true };
    }
    case 'uncertain':
      return { state: 'unconfirmed', ...known };
    case 'key-taken':
      return { state: 'unknown' };
  }
}
