import {
  ApiError,
  ProtocolError,
  ResponseObserverError,
  TimeoutError,
  TransportError,
  ValidationError,
} from '@cma/client';
import { QueryClientProvider } from '@tanstack/react-query';
import { act, renderHook } from '@testing-library/react';
import type { ReactNode } from 'react';
import { expect, it, vi } from 'vitest';
import { unavailableClient } from '../../api/client';
import { CmaReadScope } from '../../api/context';
import { fundingRefusal } from '../../test/sandboxFunding';
import { createQueryClient } from '../queryClient';
import { defineCommand } from './spec';
import { useCommand } from './useCommand';

// Without the original module, because its own imports would load the real functions first.
vi.mock('../../auth/context', () => ({
  useAuthenticatedSubject: () => 'account-1',
  useIdentityUncertain: () => false,
  useSessionReadSignal: () => undefined,
}));

/*
 * The rules of an open question, for every kind of command and every kind of answer:
 *
 * 1. It always has a button that works, at the latest at the time that the server stated.
 * 2. While the key or a look can bring the result, a button is there that cannot do the work twice.
 * 3. After one attempt without a result, a person can also start again. Not before that, and not
 *    while the server says that it is still working, which it does for two minutes at most.
 * 4. A new key exists only after a certain refusal, a success or "Start again".
 *
 * The rows say what an answer proves. They do not ask the code under test.
 */

interface Row {
  readonly name: string;
  readonly make: () => unknown;
  /** `first`: only if no earlier request with this key is without an answer. */
  readonly refuses?: 'always' | 'first';
  readonly key?: 'taken' | 'in flight';
  /** As the first answer, a server that stores its answers gives this one again for the key. */
  readonly ends?: true;
  readonly waits?: true;
}

const problem = (status: number, code?: string, waits = false) =>
  new ApiError(status, 'Server detail', code, undefined, waits ? 60_000 : undefined);

const refusals: Readonly<Record<number, Row['refuses']>> = {
  400: 'always',
  413: 'always',
  422: 'always',
  401: 'first',
  402: 'first',
  403: 'first',
  404: 'first',
  410: 'first',
  429: 'first',
};
const byStatus = [
  400, 401, 402, 403, 404, 408, 409, 410, 413, 422, 429, 500, 502, 503, 504,
].flatMap((status) =>
  [undefined, 'code_that_nobody_listed'].flatMap((code) =>
    [false, true].map((waits): Row => ({
      name: `${String(status)}${code ? ' with a code' : ''}${waits ? ' and a time' : ''}`,
      make: () => problem(status, code, waits),
      refuses: refusals[status],
      ends: status >= 500 && code ? true : undefined,
      waits: waits || undefined,
    })),
  ),
);
const byCode = (
  [
    [409, 'idempotency_in_flight', { key: 'in flight' }],
    [409, 'agent_command_key_conflict', { key: 'taken' }],
    [409, 'idempotency_recovery_required', { key: 'taken' }],
    [422, 'idempotency_key_reused', { key: 'taken' }],
    [429, 'rate_limited', { refuses: 'first' }],
    [503, 'activity_admission_unavailable', { refuses: 'first' }],
    [503, 'identity_unavailable', { refuses: 'first' }],
    [503, 'request_budget_unavailable', { refuses: 'first' }],
    [503, 'resource_request_unavailable', { refuses: 'first' }],
    [503, 'agent_owner_unavailable', {}],
    [503, 'store_failed', {}],
    [409, 'agent_operation_in_flight', {}],
    [429, 'workspace_limit_reached', { refuses: 'always' }],
    [409, 'notes_exhausted', { refuses: 'always' }],
    [400, 'readers_unknown', { refuses: 'first' }],
  ] as const
).map(([status, code, meaning]): Row => ({
  name: code,
  make: () => problem(status, code),
  ...meaning,
}));
const withoutAnswer: readonly Row[] = [
  { name: 'no connection', make: () => new TransportError('No answer') },
  { name: 'a time limit', make: () => new TimeoutError(30_000) },
  { name: 'an aborted request', make: () => new DOMException('Aborted', 'AbortError') },
  { name: 'an unreadable answer', make: () => new ProtocolError('Not a note') },
  { name: 'a failed observer', make: () => new ResponseObserverError() },
  { name: 'a plain error', make: () => new Error('A defect of this page') },
];
const answers: readonly Row[] = [
  ...byStatus,
  ...byCode,
  ...withoutAnswer,
  { name: 'billing 402', make: () => fundingRefusal(402), refuses: 'first' },
  { name: 'billing 503', make: () => fundingRefusal(503) },
  { name: 'nothing sent', make: () => new ValidationError('No secret'), refuses: 'first' },
];
const nothing: Row = { name: 'nothing', make: () => undefined };
const looks: readonly Row[] = [nothing, ...withoutAnswer, ...byStatus];
/** One for each way in which a look can end. */
const someLooks = looks.filter(
  ({ name }) =>
    !/^\d/.test(name) || ['403 with a code', '404 with a code', '503 and a time'].includes(name),
);

/** What the server and the list say now. */
const server: { send: Row; look: Row; found?: { readonly value: string } } = {
  send: nothing,
  look: nothing,
};
const keys: string[] = [];
const definition = {
  subject: 'Note',
  outcome: 'the note was added',
  shownIn: 'the notes of this document',
  send: async (_client: unknown, _target: string, _text: string, { key }: { key: string }) => {
    keys.push(key);
    const failure = server.send.make();
    if (failure !== undefined) throw failure;
    return 'note-1';
  },
  codes: { final: ['notes_exhausted'], early: ['readers_unknown'] },
  refusals: {},
};
const lookup = {
  by: 'lookup' as const,
  find: async () => {
    const failure = server.look.make();
    if (failure !== undefined) throw failure;
    return server.found;
  },
};
const commands = {
  '24 hours, look': defineCommand<string, string>({
    ...definition,
    name: 'table.stored',
    keyLasts: '24 hours',
    settle: lookup,
  }),
  'forever, look': defineCommand<string, string>({
    ...definition,
    name: 'table.known',
    keyLasts: 'forever',
    settle: lookup,
  }),
  'forever, repeat': defineCommand<string, string>({
    ...definition,
    name: 'table.repeated',
    keyLasts: 'forever',
    settle: { by: 'repeat' },
  }),
  'never, look': defineCommand<string, string>({
    ...definition,
    name: 'table.ignored',
    keyLasts: 'never',
    settle: lookup,
  }),
};
type Kind = keyof typeof commands;
const kinds = Object.keys(commands) as Kind[];

const cache = createQueryClient();
function Page({ children }: { readonly children: ReactNode }) {
  return (
    <QueryClientProvider client={cache}>
      <CmaReadScope client={unavailableClient}>{children}</CmaReadScope>
    </QueryClientProvider>
  );
}

let targets = 0;
/**
 * Gives a command, tries to settle it four times, and starts again. Returns every broken rule.
 * `last` replaces the later answers from the fourth request on.
 */
async function breaks(
  kind: Kind,
  first: Row,
  later: Row,
  look: Row,
  last = later,
): Promise<string[]> {
  const found: string[] = [];
  const target = `document-${String(targets++)}`;
  const { result, unmount } = renderHook(() => useCommand(commands[kind], target), {
    wrapper: Page,
  });
  keys.length = 0;
  server.send = first;
  server.look = look;
  const at = Date.now();
  /** The server gives this for the key again, or it knows the key from another request. */
  let ended: 'stored' | 'taken' | undefined;

  for (let attempts = 0; attempts <= 4; attempts++) {
    const step = `${kind} | first ${first.name}, later ${later.name}, look ${look.name} | ${String(attempts)}`;
    const broken = (rule: string) => found.push(`${step}: ${rule}`);
    const sent = keys.length;
    await act(async () => {
      const { current } = result;
      if (current.state === 'uncertain') await (current.check ?? current.repeat)?.();
      else current.run?.('Hello');
    });
    const answer = keys.length > sent ? server.send : undefined;
    server.send = keys.length < 3 ? later : last;
    if (keys.length > sent + 1) broken('one press sent two requests');
    if (new Set(keys).size > 1) broken('the open question got a new key');
    if (answer?.key === 'taken') ended = 'taken';
    // Later, the same error can come from in front of the command.
    else if (kind === '24 hours, look' && answer?.ends && attempts === 0) ended = 'stored';

    const { current } = result;
    const isCertain =
      answer?.refuses === 'always' ||
      (answer?.refuses === 'first' && attempts === 0) ||
      (ended === 'stored' && look === nothing);
    if (isCertain) {
      if (current.state !== 'refused') broken('a certain refusal is not shown as one');
      break;
    }
    if (current.state !== 'uncertain') {
      broken(`a new key without proof, in the state ${current.state}`);
      break;
    }
    if (current.run) broken('a new command beside the open question');
    const { check, repeat, restart, retryAt } = current;
    if (!check && !repeat && !restart) broken('no button');
    const canTell = kind !== 'forever, repeat' || !ended;
    if (canTell && !check && !repeat) broken('no safe action');
    if (repeat && (kind === 'never, look' || ended)) broken('a repeat that cannot be right');
    const looked = attempts > 0 && !answer;
    if (looked && kind !== 'never, look' && !ended && !repeat) broken('no repeat after a look');
    const working = answer?.key === 'in flight';
    // The page looks by itself after an answer that ends the key, and that is an attempt, too.
    const tried = attempts > 0 || ended !== undefined;
    if (tried && !working && !restart) broken('no way to start again');
    if (restart && (working || !tried)) broken('starts again too early');
    const isStated = (answer ?? look).waits || (ended && look.waits);
    if (retryAt !== undefined && (!isStated || retryAt > at + 90_000))
      broken('waits for a time that nobody stated');
  }

  const { current } = result;
  if (current.state === 'uncertain' && current.restart) {
    act(() => current.restart?.());
    await act(async () => result.current.run?.('Hello'));
    if (new Set(keys).size !== 2) found.push(`${kind} | ${later.name}: the old key came back`);
  }
  unmount();
  return found;
}

const report = (found: readonly string[]) => expect(found, found.join('\n')).toEqual([]);

it.each(answers)('keeps the rules if the first answer is $name', async (first) => {
  const found: string[] = [];
  for (const kind of kinds)
    for (const look of [nothing, ...withoutAnswer.slice(0, 1)])
      found.push(...(await breaks(kind, first, withoutAnswer[0]!, look)));
  report(found);
});

it.each(answers)('keeps the rules if a repeated request brings $name', async (later) => {
  const found: string[] = [];
  for (const kind of kinds) {
    if (kind === 'never, look') continue;
    for (const look of kind === 'forever, repeat' ? [nothing] : someLooks)
      found.push(...(await breaks(kind, withoutAnswer[0]!, later, look)));
  }
  report(found);
});

it.each(looks)('keeps the rules if a look brings $name', async (look) => {
  const found: string[] = [];
  for (const kind of kinds)
    if (kind !== 'forever, repeat')
      found.push(...(await breaks(kind, withoutAnswer[0]!, withoutAnswer[0]!, look)));
  report(found);
});

it('leaves a person with one button only until the server stops to say that it works', async () => {
  // The server's process died. Two minutes after the first request, its answer changes.
  const row = (code: string) => answers.find(({ name }) => name === code)!;
  const [working, stopped] = [row('idempotency_in_flight'), row('idempotency_recovery_required')];
  const found: string[] = [];
  for (const kind of ['24 hours, look', 'forever, look', 'forever, repeat'] as const)
    found.push(...(await breaks(kind, withoutAnswer[0]!, working, nothing, stopped)));
  report(found);
});

it.each([
  ['24 hours, look', 'a look'],
  ['24 hours, look', 'the same request'],
  ['forever, look', 'a look'],
  ['forever, look', 'the same request'],
  ['forever, repeat', 'the same request'],
  ['never, look', 'a look'],
] as const)('ends an open question of the kind "%s" if %s brings the success', async (kind, by) => {
  const { result, unmount } = renderHook(() => useCommand(commands[kind], `${kind} ${by}`), {
    wrapper: Page,
  });
  const press = () =>
    act(async () => {
      const { current } = result;
      if (current.state === 'uncertain') await (current.check ?? current.repeat)?.();
    });
  keys.length = 0;
  server.send = withoutAnswer[0]!;
  server.look = nothing;
  await act(async () => result.current.run?.('Hello'));
  server.send = nothing;
  if (by === 'a look') server.found = { value: 'note-1' };
  else if (kind !== 'forever, repeat') await press();
  await press();
  server.found = undefined;
  expect(result.current).toMatchObject({
    state: 'done',
    value: 'note-1',
    message: 'The note was added.',
  });
  expect(new Set(keys).size).toBe(1);
  // Only now is there a new key.
  await act(async () => result.current.run?.('Hello'));
  expect(result.current).toMatchObject({ state: 'done', message: undefined });
  expect(new Set(keys).size).toBe(2);
  unmount();
});
