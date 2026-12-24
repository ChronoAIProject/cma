import { useId, useLayoutEffect, useRef, useSyncExternalStore } from 'react';
import { useCmaClient } from '../../api/context';
import { useRetryCooldown } from '../../vocabulary/useRetryCooldown';
import { useQuerySession } from '../queryIdentity';
import { useResourceQueryClient } from '../resourceQuery';
import { useSandboxFunding } from '../sandboxStanding';
import {
  fundingSentence,
  interrupted,
  lookUp,
  send,
  type Refused,
  type Sent,
  type Uncertain,
} from './attempt';
import { openCommands } from './openCommands';
import type { CommandSpec } from './spec';

type Question<Input> = Pick<Uncertain, 'state' | 'message' | 'retryAt'> & {
  readonly input: Input;
  /** Somebody pressed the button of this question, here or in another component. */
  readonly working?: true;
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
  /**
   * Takes a known result away, for example when a person changes what was refused. An open
   * question stays, and so does a refusal until the time that the server stated.
   */
  readonly clear: () => void;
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
 * sent or settled the command, and only while that component is on the page. `doubted` says that a
 * person first had to find out what happened. The same component gets `onRefused`, for a form that
 * marks the field that the server did not accept.
 */
export function useCommand<Input, T>(
  spec: CommandSpec<Input, T>,
  target: string,
  onDone?: (value: T, input: Input, doubted: boolean) => void,
  onRefused?: (refusal: Refused, input: Input) => void,
): Command<Input, T> {
  const client = useCmaClient();
  const commands = openCommands(useResourceQueryClient());
  const funding = useSandboxFunding();
  const { subject: account } = useQuerySession();
  const self = useId();
  const id = JSON.stringify([account ?? null, spec.name, target]);

  const mounted = useRef<{
    readonly id: string;
    readonly onDone?: typeof onDone;
    readonly onRefused?: typeof onRefused;
  }>(undefined);
  useLayoutEffect(() => {
    mounted.current = { id, onDone, onRefused };
    return () => {
      mounted.current = undefined;
    };
  }, [id, onDone, onRefused]);
  useLayoutEffect(() => () => commands.forgetResult(id, self), [commands, id, self]);

  const { keep } = spec;
  const restore = () => {
    try {
      const kept = keep?.read(target);
      return kept && { open: { ...kept, question: interrupted(spec) } };
    } catch {
      console.warn(`Could not read the kept command ${spec.name}.`);
      return undefined;
    }
  };
  const entry = useSyncExternalStore(commands.subscribe, () => commands.get(id, restore));
  const result = entry?.result?.by === self ? entry.result : undefined;
  // `RetryButton` waits by itself. This holds back `run` and `clear`, for a form with its own button.
  const waiting = useRetryCooldown(
    result?.answer.state === 'refused' ? result.answer.retryAt : undefined,
  );

  const settle = async (sent: Sent<Input>) => {
    // Each component that shows the question has a button for it. The first press counts for all.
    const current = commands.get(id);
    if (current?.open !== sent || current.working) return;
    const { question } = sent;
    if (question) commands.set(id, { open: sent, working: true });
    const place = { spec, client, target, signal: commands.signal };
    const { answer, error } =
      question?.next === 'check'
        ? { answer: await lookUp(place, sent, question.otherwise) }
        : await send(place, sent);
    if (error !== undefined) funding?.reportRefusal(error);
    // An answer without a next step tells the person to load the page again to start afresh.
    if (answer.state !== 'uncertain' || !answer.next) {
      try {
        keep?.settle(target, sent, answer.state === 'done' ? answer.value : undefined);
      } catch {
        // A reload then asks about a settled command. That sends nothing by itself.
        console.warn(`Could not settle the kept command ${spec.name}.`);
      }
    }
    if (answer.state === 'uncertain') {
      commands.set(id, { open: { ...sent, question: answer } });
      return;
    }
    const here = mounted.current?.id === id ? mounted.current : undefined;
    const doubted = question !== undefined;
    const result = { by: self, input: sent.input, answer, doubted };
    commands.set(id, here && { result });
    if (answer.state === 'done') here?.onDone?.(answer.value, sent.input, doubted);
    else here?.onRefused?.(answer, sent.input);
  };

  const run = (input: Input) => {
    // A handler from before a change of account or resource must not act for the new one.
    if (mounted.current?.id !== id || commands.get(id)?.open) return;
    const refuse = (message: string) => {
      const answer = { state: 'refused', message } as const;
      commands.set(id, { result: { by: self, input, answer, doubted: false } });
    };
    if (spec.spends && funding && !funding.canSpend()) {
      const restricted = funding.blocked && !funding.unavailable;
      refuse(fundingSentence(restricted ? 402 : 503));
      return;
    }
    const sent = { input, key: spec.key?.(input) ?? crypto.randomUUID(), sentAt: Date.now() };
    try {
      keep?.write(target, sent);
    } catch {
      refuse(
        'Your browser could not keep a record of this request, so it was not sent. Allow this site to store data, then try again.',
      );
      return;
    }
    commands.set(id, { open: sent });
    void settle(sent);
  };

  const { subject } = spec;
  const clear = () => {
    if (!waiting) commands.forgetResult(id, self);
  };
  if (entry?.open) {
    const sent = entry.open as Sent<Input>;
    const { input, question } = sent;
    if (!question) return { subject, state: 'sending', input, clear };
    const { state, message, retryAt, next } = question;
    const act = () => settle(sent);
    const action = next === 'check' ? { check: act } : next === 'repeat' ? { repeat: act } : {};
    const { working } = entry;
    return { subject, state, message, retryAt, working, input, clear, ...action };
  }
  if (!result) return { subject, state: 'idle', run, clear };
  const { answer, doubted } = result;
  if (answer.state === 'refused')
    return {
      subject,
      ...answer,
      input: result.input as Input,
      run: waiting ? undefined : run,
      clear,
    };
  const message = doubted
    ? `${spec.outcome.charAt(0).toUpperCase()}${spec.outcome.slice(1)}.`
    : undefined;
  return { subject, state: 'done', value: answer.value as T, message, run, clear };
}
