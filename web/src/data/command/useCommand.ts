import { useId, useLayoutEffect, useRef, useSyncExternalStore } from 'react';
import { useCmaClient } from '../../api/context';
import { usePresenceExiting } from '../../vocabulary/presence';
import { useRetryCooldown } from '../../vocabulary/useRetryCooldown';
import { useQuerySession } from '../queryIdentity';
import { useResourceQueryClient } from '../resourceQuery';
import { useSandboxFunding } from '../sandboxStanding';
import { fundingSentence } from '../fundingActionMessage';
import {
  interrupted,
  lookUp,
  send,
  unreadable,
  unreceived,
  type AnyCommand,
  type Refused,
  type Sent,
  type Uncertain,
} from './attempt';
import { openCommands, type Restarted } from './openCommands';
import type { CommandSpec } from './spec';

const NOT_SENT = 'This was not sent, and nothing changed. Try again.';
const RESTARTED = 'You can start again now.';
/** Stands for the key of a record that the browser cannot read. */
const UNREADABLE_KEY = '';

type Question<Input> = Pick<Uncertain, 'state' | 'message' | 'retryAt'> & {
  /** Somebody pressed a button of this question, here or in another component. */
  readonly working?: true;
  /** The account is being checked, so a press does nothing. Hold the button, but keep its focus. */
  readonly held?: boolean;
  /**
   * A person looks for the result, as the message says, and then gives up the question with this.
   * Only then is there a new command, with a new key.
   */
  readonly restart?: () => void;
} & (
    | {
        /** Looks what became of the command. It never sends it. */
        readonly check: () => Promise<void>;
        readonly repeat?: undefined;
        readonly input: Input;
      }
    | {
        /** Sends the same request with the same key, so the server cannot do it twice. */
        readonly repeat: () => Promise<void>;
        readonly check?: undefined;
        readonly input: Input;
      }
    | {
        readonly restart: () => void;
        readonly check?: undefined;
        readonly repeat?: undefined;
        /** Missing if the browser cannot read its record of the command. */
        readonly input?: Input;
      }
  );

export type Command<Input, T> = {
  readonly subject: string;
  /**
   * Gives a new command. Missing while one is on its way, while it is unknown what became of
   * it, until the time that the server stated, and while the account is being checked. Hold the
   * button then. Do not disable it, because that takes its focus away.
   */
  readonly run?: (input: Input) => void;
  /**
   * Takes a known result away, for example when a person changes what was refused. An open
   * question stays, and so does a refusal until the time that the server stated.
   */
  readonly clear: () => void;
} & (
  | {
      readonly state: 'idle';
      /** Says that the person ended an open question. */
      readonly message?: string;
    }
  | { readonly state: 'sending'; readonly input: Input }
  | {
      readonly state: 'done';
      readonly value: T;
      /** Says that it happened, if that was in doubt. */
      readonly message?: string;
    }
  | (Omit<Refused, 'billing'> & { readonly input: Input })
  | Question<Input>
);

/**
 * What a component does with a result, beside showing it. `onDone` and `onRefused` run only in the
 * component that sent or settled the command, and only while it is open.
 */
export interface OnResult<Input, T> {
  /** `doubted` says that a person first had to find out what happened. */
  readonly onDone?: (value: T, input: Input, doubted: boolean) => void;
  /** For a form that marks the field that the server did not accept. */
  readonly onRefused?: (refusal: Refused, input: Input) => void;
  /**
   * Another component settled the open question, or the one that asked is gone. Every open
   * component that names the command shows the sentence by itself and runs this once. `onDone` does
   * not run, because it could clear or close a form that contains something else by now. The value
   * can be older than what the page has read since.
   */
  readonly onLate?: (value: T) => void;
}

/**
 * The only way for a component to change something on the server. Every component that names the
 * same command and target sees the same open question, and what became of it. A result reaches a
 * person even if the component that asked is gone: the others show it, and it waits if there is none.
 *
 * Nothing is sent while the account is checked or nobody is signed in. Such a press is dropped. A
 * request that is already on its way goes on, and its answer waits for the same account.
 */
export function useCommand<Input, T>(
  spec: CommandSpec<Input, T>,
  target: string,
  on?: OnResult<Input, T>,
): Command<Input, T>;
export function useCommand<Input, T>(
  spec: CommandSpec<Input, T, true>,
  target: string,
  on: OnResult<Input, T> & Required<Pick<OnResult<Input, T>, 'onLate'>>,
): Command<Input, T>;
export function useCommand<Input, T>(
  spec: AnyCommand<Input, T>,
  target: string,
  { onDone, onRefused, onLate }: OnResult<Input, T> = {},
): Command<Input, T> {
  const client = useCmaClient();
  const commands = openCommands(useResourceQueryClient());
  const funding = useSandboxFunding();
  const { subject: account, ready } = useQuerySession();
  const self = useId();
  const id = JSON.stringify([account ?? null, spec.name, target]);

  // A closed dialog stays on the page for its exit animation. Nobody reads a result there.
  const leaving = usePresenceExiting();
  const mounted = useRef<{ readonly id: string } & OnResult<Input, T>>(undefined);
  useLayoutEffect(() => {
    if (leaving) return;
    mounted.current = { id, onDone, onRefused, onLate };
    return () => {
      mounted.current = undefined;
    };
  }, [id, leaving, onDone, onRefused, onLate]);
  useLayoutEffect(() => {
    if (leaving) return;
    return () =>
      // React can run this and mount the same component again at once. Then it keeps its result.
      queueMicrotask(() => {
        if (mounted.current?.id !== id) commands.leaveResult(id, self);
      });
  }, [commands, id, leaving, self]);

  const { keep } = spec;
  const owner = account === undefined ? undefined : { account, target };
  const restore = () => {
    try {
      const kept = owner && keep?.read(owner);
      return kept && { open: { ...kept, question: interrupted(spec, kept) } };
    } catch {
      console.warn(`Could not read the kept command ${spec.name}.`);
      const unknown = { input: undefined, key: UNREADABLE_KEY, sentAt: 0 };
      return { open: { ...unknown, question: unreadable(spec) } };
    }
  };
  const entry = useSyncExternalStore(commands.subscribe, () => commands.get(id, restore));
  const shared = entry?.result?.shared && !leaving ? entry.result : undefined;
  const heard = useRef<object>(undefined);
  useLayoutEffect(() => {
    if (!shared) return;
    commands.show(id, self);
    // React can run this twice for the same result.
    if (heard.current === shared) return;
    heard.current = shared;
    if (shared.answer.state === 'done') mounted.current?.onLate?.(shared.answer.value as T);
  }, [commands, id, self, shared]);
  const result = shared ?? (entry?.result?.shownBy.has(self) ? entry.result : undefined);
  // `RetryButton` waits by itself. This holds back `run` and `clear`, for a form with its own button.
  const waiting = useRetryCooldown(
    result?.answer.state === 'refused' ? result.answer.retryAt : undefined,
  );

  /** False if another tab replaced the record with a command of its own, or removed it. */
  const isKept = ({ key }: Sent<Input>) => {
    try {
      return owner !== undefined && keep?.read(owner)?.key === key;
    } catch {
      return key === UNREADABLE_KEY;
    }
  };

  const settle = async (sent: Sent<Input>) => {
    // Each component that shows the question has a button for it. The first press counts for all.
    const current = commands.get(id);
    if (current?.open !== sent || current.working) return;
    const { question } = sent;
    if (question) commands.set(id, { open: sent, working: true });
    const billing = funding?.scope;
    const { signal } = commands;
    const place = { spec, client, target, signal, billing };
    const given =
      question?.safe === 'check'
        ? { answer: await lookUp(place, sent, question.ended) }
        : await send(place, sent);
    if (!commands.mayAct()) await commands.confirmed(signal);
    // Another account must not see the answer. The one that asked can still look for it later.
    const answer =
      signal.aborted && given.answer.state !== 'uncertain' ? unreceived(spec, sent) : given.answer;
    if (given.error !== undefined && !signal.aborted) funding?.reportRefusal(given.error);
    if (answer.state !== 'uncertain' && keep && owner && isKept(sent)) {
      try {
        keep.settle(owner, sent, answer.state === 'done' ? answer.value : undefined);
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
    const shownBy = new Set(here ? [self] : []);
    const result = { shared: doubted || !here, shownBy, input: sent.input, answer };
    // This component runs `onDone` instead of `onLate`.
    if (here) heard.current = result;
    commands.set(id, { result });
    if (answer.state === 'done') here?.onDone?.(answer.value, sent.input, doubted);
    else here?.onRefused?.(answer, sent.input);
  };

  // A handler from before a change of account or resource must not act for the new one.
  const mayAct = () => mounted.current?.id === id && commands.mayAct();

  const showHere = (input: Input, answer: Refused | Restarted) =>
    commands.set(id, { result: { shared: false, shownBy: new Set([self]), input, answer } });

  const run = (input: Input) => {
    // Without an account nobody could find the record of this command again.
    if (!mayAct() || commands.get(id)?.open || (keep && !owner)) return;
    const refuse = (message: string, billing?: string) => {
      const about = billing === undefined ? undefined : { scope: funding?.scope, message: billing };
      showHere(input, { state: 'refused', message, billing: about });
    };
    if (spec.spends && funding && !funding.canSpend()) {
      const restricted = funding.blocked && !funding.unavailable;
      refuse(NOT_SENT, fundingSentence(restricted ? 402 : 503));
      return;
    }
    const fixed = spec.key?.(input);
    const isUsable = fixed !== undefined && !commands.isAbandoned(id, fixed);
    const key = isUsable ? fixed : crypto.randomUUID();
    const sent = { input, key, sentAt: Date.now() };
    try {
      if (keep && owner) keep.write(owner, sent);
    } catch {
      refuse(
        'Your browser could not keep a record of this request, so it was not sent. Allow this site to store data, then try again.',
      );
      return;
    }
    commands.set(id, { open: sent });
    void settle(sent);
  };

  /** A person looked for the result and decided. This is the only end without an answer. */
  const restart = (sent: Sent<Input>) => {
    const current = commands.get(id);
    if (!mayAct() || current?.open !== sent || current.working) return;
    try {
      if (keep && owner && isKept(sent)) keep.forget(owner);
    } catch {
      // A reload then asks once more. That sends nothing by itself.
      console.warn(`Could not remove the kept command ${spec.name}.`);
    }
    commands.abandon(id, sent.key);
    showHere(sent.input, { state: 'idle', message: RESTARTED });
  };

  const { subject } = spec;
  const clear = () => {
    if (!waiting) commands.forgetResult(id, self);
  };
  // What billing refused is about billing only while the page still has the same billing state.
  const textOf = ({ message, billing }: Pick<Refused, 'message' | 'billing'>) =>
    billing && funding?.enabled && billing.scope === funding.scope ? billing.message : message;

  if (entry?.open) {
    const sent = entry.open as Sent<Input>;
    const { input, question } = sent;
    if (!question) return { subject, state: 'sending', input, clear };
    const { state, retryAt, safe } = question;
    const message = textOf(question);
    const { working } = entry;
    const held = ready ? undefined : true;
    const end = () => restart(sent);
    const shown = { subject, state, message, retryAt, working, held, input, clear };
    if (!safe) return { ...shown, restart: end };
    const act = async () => {
      if (mayAct()) await settle(sent);
    };
    const both = { ...shown, restart: question.restart ? end : undefined };
    return safe === 'check' ? { ...both, check: act } : { ...both, repeat: act };
  }
  const offered = ready && !waiting ? run : undefined;
  if (!result) return { subject, state: 'idle', run: offered, clear };
  const { answer } = result;
  if (answer.state === 'idle') return { subject, ...answer, run: offered, clear };
  if (answer.state === 'refused') {
    const { state, code, field, details, retryAt } = answer;
    const refusal = { state, code, field, details, retryAt, message: textOf(answer) };
    const input = result.input as Input;
    return { subject, ...refusal, input, run: offered, clear };
  }
  const message = result.shared
    ? `${spec.outcome.charAt(0).toUpperCase()}${spec.outcome.slice(1)}.`
    : undefined;
  return { subject, state: 'done', value: answer.value as T, message, run: offered, clear };
}
