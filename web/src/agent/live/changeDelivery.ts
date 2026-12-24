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

type Changed = Omit<Extract<InputEvent, { type: 'changed' }>, 'type'>;

/**
 * Without a text it removes the message. Gives nothing if the press was not taken, and fails if the
 * text is too long or the browser cannot save it. Then the text stays where it is written.
 */
export function changeMessage(owner: InputOwner, server: ChangeServer, changed: Changed) {
  if (changed.text !== undefined) requireLength(changed.text);
  if (!owner.request({ type: 'changed', ...changed })) return undefined;
  return submit(owner, server, changed.key, 'none');
}

/** For a person. */
export async function repeatChange(owner: InputOwner, server: ChangeServer, key: string) {
  if (owner.request({ type: 'change-repeated', key }))
    await submit(owner, server, key, 'unanswered');
}

async function submit(
  owner: InputOwner,
  server: ChangeServer,
  key: string,
  earlier: Parameters<typeof commandAnswer>[1],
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
    result = failed(error, sent ? commandAnswer(error, earlier) : notSent);
  }
  owner.report({ type: 'change-answered', key, result });
}

function failed(error: unknown, answer: CommandAnswer): ChangeResult {
  const known = error instanceof ApiError ? stated(error) : undefined;
  switch (answer) {
    case 'refused':
      return { state: 'refused', reason: known ? known.reason : messageError(error) };
    case 'uncertain':
      return { state: 'unconfirmed', ...known };
    case 'key-taken':
      return { state: 'unknown', reason: known?.reason };
  }
}
