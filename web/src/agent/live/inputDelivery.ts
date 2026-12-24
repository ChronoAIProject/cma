/**
 * The way of one message to the server: what is asked, read and sent, and in which order.
 * The two protocols differ in their requests only.
 */
import { ApiError } from '@cma/client';
import { commandAnswer } from '../../vocabulary/commandAnswer';
import { limitMessage } from '../../vocabulary/limits';
import { errorMessage } from '../controllerError';
import { InterruptionNotSubmittedError } from '../transport/interruption';
import {
  repeatable,
  type AdmittedInput,
  type Input,
  type InputEvent,
  type InputMessage,
  type MessageRequest,
  type MessageResult,
} from './input';

export interface InputServer {
  /**
   * The command that the key created, or nothing if the server does not know the key. An
   * interruption has no such question. Its repeated request is answered with its receipt.
   */
  readonly find?: (message: InputMessage) => Promise<string | undefined>;
  /** Reads the conversation and the queue to their present end and reports both. */
  readonly refresh: () => Promise<void>;
  /**
   * Makes one request, the identical one for the same message every time, and gives what the
   * server admitted. It fails with the answer to that request, never with the one to a question.
   */
  readonly submit: (
    message: InputMessage,
    rekeyed: (to: string, request: MessageRequest) => void,
  ) => Promise<AdmittedInput>;
}

export interface InputOwner {
  readonly state: () => Input;
  /** Takes a press and says whether it starts a request. The caller sends only then. */
  readonly request: (press: InputPress) => boolean;
  readonly report: (event: InputEvent) => void;
  /** The sign-in that this browser knows about now. */
  readonly signIn: () => string;
  /** Puts a text that was not sent back into the message box, if the box is empty. */
  readonly restore: (text: string) => boolean;
}

export type InputPress = Extract<InputEvent, { type: 'pressed' | 'asked' }>;
type Pressed = Omit<Extract<InputEvent, { type: 'pressed' }>, 'type'>;

export async function sendMessage(owner: InputOwner, server: InputServer, pressed: Pressed) {
  if (!owner.request({ type: 'pressed', ...pressed })) return;
  await submit(owner, server, pressed.id, 'none');
}

/** For a person. Sends the same request again, but only if the first one never arrived. */
export async function continueMessage(owner: InputOwner, server: InputServer, id: string) {
  if (!owner.request({ type: 'asked', id })) return;
  const message = inPhase(owner, id, 'checking');
  if (!message) return;
  try {
    const commandId = await server.find?.(message);
    if (commandId !== undefined) {
      owner.report({ type: 'answered', id, result: { state: 'accepted', commandId } });
      return;
    }
    await server.refresh();
  } catch (error) {
    owner.report({ type: 'answered', id, result: await unanswered(error, server) });
    return;
  }
  if (!inPhase(owner, id, 'checking')) return;
  const answer = repeatable(owner.state(), id, owner.signIn());
  if (answer !== true) {
    owner.report({ type: 'answered', id, result: { state: 'unknown', because: answer } });
    return;
  }
  owner.report({ type: 'repeated', id });
  await submit(owner, server, id, 'unanswered');
}

/** Without a person. It only asks, so that opening a page never sends anything. */
export async function checkMessage(owner: InputOwner, server: InputServer, id: string) {
  if (!server.find) return;
  if (!owner.request({ type: 'asked', id, automatic: true })) return;
  const message = inPhase(owner, id, 'checking');
  if (!message) return;
  let result: MessageResult;
  try {
    const commandId = await server.find(message);
    result = commandId === undefined ? { state: 'unconfirmed' } : { state: 'accepted', commandId };
  } catch (error) {
    result = await unanswered(error, server);
  }
  owner.report({ type: 'answered', id, result });
}

function inPhase({ state }: InputOwner, id: string, phase: 'sending' | 'checking') {
  return state().messages.find((message) => message.id === id && message.delivery.phase === phase);
}

/** Whether an attempt with the same key still has no answer. Then no error can refuse it. */
type Earlier = Parameters<typeof commandAnswer>[1];

async function submit(owner: InputOwner, server: InputServer, pressed: string, before: Earlier) {
  const message = inPhase(owner, pressed, 'sending');
  if (!message) return;
  let id = pressed;
  let earlier = before;
  let result: MessageResult;
  try {
    const admitted = await server.submit(message, (to, request) => {
      owner.report({ type: 'rekeyed', id, to, request });
      id = to;
      earlier = 'none';
    });
    result = { state: 'accepted', ...admitted };
  } catch (error) {
    result = refused(error, earlier) ?? (await unanswered(error, server));
  }
  owner.report({ type: 'answered', id, result });
  if (result.state === 'unconfirmed') await checkMessage(owner, server, id);
  // A suggested answer never was in the box.
  if (result.state === 'refused' && message.request?.kind !== 'answer')
    if (owner.restore(message.text)) owner.report({ type: 'returned', id });
}

/** The request may have arrived. A question about it that fails ends the same way. */
async function unanswered(error: unknown, server: InputServer): Promise<MessageResult> {
  if (commandAnswer(error, 'unanswered') === 'key-taken') {
    // Neither this key nor a new one can help. The conversation may show what happened.
    await server.refresh().catch(() => undefined);
    return { state: 'unknown', because: 'key-taken' };
  }
  return { state: 'unconfirmed', ...(error instanceof ApiError ? stated(error) : {}) };
}

function refused(error: unknown, earlier: Earlier): MessageResult | undefined {
  // An interruption can stop before its request leaves the page.
  const certain =
    error instanceof InterruptionNotSubmittedError
      ? earlier === 'none'
      : commandAnswer(error, earlier) === 'refused';
  if (!certain) return;
  return error instanceof ApiError
    ? { state: 'refused', ...stated(error) }
    : { state: 'refused', reason: errorMessage(error) };
}

/** The text and the button follow the same time. */
function stated(error: ApiError) {
  const retryAt = error.retryAfterMs === undefined ? undefined : Date.now() + error.retryAfterMs;
  return { reason: limitMessage(error, retryAt) ?? errorMessage(error), retryAt };
}
