import { useId, useLayoutEffect, useRef, useSyncExternalStore } from 'react';
import { useCmaClient } from '../../api/context';
import { useRetryCooldown } from '../../ui/useRetryCooldown';
import { useQuerySession } from '../queryIdentity';
import { useResourceQueryClient } from '../resourceQuery';
import { useSandboxFunding } from '../sandboxStanding';
import { fundingSentence, lookUp, send, type Refused, type Sent, type Uncertain } from './attempt';
import { openCommands } from './openCommands';
import type { CommandSpec } from './spec';

type Question<Input> = Pick<Uncertain, 'state' | 'message' | 'retryAt'> & {
  readonly input: Input;
} & (
    | {
        /** Looks what became of the command. It never sends it. */
        readonly check: () => Promise<void>;
        readonly repeat?: undefined;
      }
    | {
        /** Sends the same request with the same key, so the server cannot do it twice. */
        readonly repeat: () => Promise<void>;
        readonly check?: undefined;
      }
    | {
        /** Neither can tell. The message says what a person can do. */
        readonly check?: undefined;
        readonly repeat?: undefined;
      }
  );

export type Command<Input, T> = {
  readonly subject: string;
  /**
   * Gives a new command. Missing while one is on its way, while it is unknown what became of
   * it, and until the time that the server stated.
   */
  readonly run?: (input: Input) => void;
} & (
  | { readonly state: 'idle' }
  | { readonly state: 'sending'; readonly input: Input }
  | {
      readonly state: 'done';
      readonly value: T;
      /** Says that it happened, if that was in doubt. */
      readonly message?: string;
    }
  | (Refused & { readonly input: Input })
  | Question<Input>
);

/**
 * The only way for a component to change something on the server. Every component that names the
 * same command and target sees the same open question. `onDone` runs only in the component that
 * sent or settled the command, and only while that component is on the page.
 */
export function useCommand<Input, T>(
  spec: CommandSpec<Input, T>,
  target: string,
  onDone?: (value: T) => void,
): Command<Input, T> {
  const client = useCmaClient();
  const commands = openCommands(useResourceQueryClient());
  const funding = useSandboxFunding();
  const { subject: account } = useQuerySession();
  const self = useId();
  const id = JSON.stringify([account ?? null, spec.name, target]);

  const mounted = useRef<{ readonly id: string; readonly onDone?: (value: T) => void }>(undefined);
  useLayoutEffect(() => {
    mounted.current = { id, onDone };
    return () => {
      mounted.current = undefined;
    };
  }, [id, onDone]);
  useLayoutEffect(() => () => commands.forgetResult(id, self), [commands, id, self]);

  const entry = useSyncExternalStore(commands.subscribe, () => commands.get(id));
  const result = entry?.result?.by === self ? entry.result : undefined;
  const waiting = useRetryCooldown(
    result?.answer.state === 'refused' ? result.answer.retryAt : undefined,
  );

  const settle = async (sent: Sent<Input>) => {
    const { question } = sent;
    const place = { spec, client, target, signal: commands.signal };
    const { answer, error } =
      question?.next === 'check'
        ? { answer: await lookUp(place, sent, question.otherwise) }
        : await send(place, sent);
    if (error !== undefined) funding?.reportRefusal(error);
    // Two components can settle one command at once. The first result counts for both.
    if (commands.get(id)?.open?.key !== sent.key) return;
    if (answer.state === 'uncertain') {
      commands.set(id, { open: { ...sent, question: answer } });
      return;
    }
    const here = mounted.current?.id === id ? mounted.current : undefined;
    const result = { by: self, input: sent.input, answer, doubted: question !== undefined };
    commands.set(id, here && { result });
    if (answer.state === 'done') here?.onDone?.(answer.value);
  };

  const run = (input: Input) => {
    if (commands.get(id)?.open) return;
    if (spec.spends && funding && !funding.canSpend()) {
      const restricted = funding.blocked && !funding.unavailable;
      const message = fundingSentence(restricted ? 402 : 503);
      const answer = { state: 'refused', message } as const;
      commands.set(id, { result: { by: self, input, answer, doubted: false } });
      return;
    }
    const sent = { input, key: crypto.randomUUID(), sentAt: Date.now() };
    commands.set(id, { open: sent });
    void settle(sent);
  };

  const { subject } = spec;
  if (entry?.open) {
    const sent = entry.open as Sent<Input>;
    const { input, question } = sent;
    if (!question) return { subject, state: 'sending', input };
    const { state, message, retryAt, next } = question;
    const act = () => settle(sent);
    const action = next === 'check' ? { check: act } : next === 'repeat' ? { repeat: act } : {};
    return { subject, state, message, retryAt, input, ...action };
  }
  if (!result) return { subject, state: 'idle', run };
  const { answer, doubted } = result;
  if (answer.state === 'refused')
    return { subject, ...answer, input: result.input as Input, run: waiting ? undefined : run };
  const message = doubted
    ? `${spec.outcome.charAt(0).toUpperCase()}${spec.outcome.slice(1)}.`
    : undefined;
  return { subject, state: 'done', value: answer.value as T, message, run };
}
