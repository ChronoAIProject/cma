import { act } from '@testing-library/react';
import { beforeEach, expect, it, vi } from 'vitest';
import { unavailableClient, type CmaWebClient } from '../../api/client';
import { deferred } from '../testing/deferred.test-support';
import {
  all,
  app,
  busy,
  detail,
  failure,
  get,
  idle,
  list,
  open,
  ofBot,
  owner,
  ownerOf,
  polledList,
  readsDetail,
  readsList,
  readsOwner,
  setUpReads,
  switchAccount,
  tick,
  type Bot,
} from './read.test-support';
import { defineRead } from './spec';
import { useRead } from './useRead';
import { useReadCache } from './useReadCache';

const part = vi.fn<(id: string) => Promise<string>>();
const polledOwner = defineRead({
  ...readsOwner,
  name: 'test.polledOwner',
  partOf: ofBot,
  every: () => 5_000,
});
const aboutBot = { ...readsDetail, name: 'bot.detail', about: ofBot } as const;
const live = defineRead({ ...aboutBot, every: () => 5_000 });
/** It polls, but it leaves the next attempt to the user after a failure. */
const untilFailure = defineRead({ ...aboutBot, every: (_bot, error) => (error ? false : 5_000) });
const unpolled = defineRead(aboutBot);
let strangePause = 0;
const strange = defineRead({ ...aboutBot, every: () => strangePause });
const shareLink = defineRead({
  ...readsOwner,
  name: 'bot.detail',
  about: (link) => (link.startsWith('b') ? ofBot(link) : undefined),
});

/** A part of the resource, such as its comments or its sharing settings. */
const partOf = defineRead({
  name: 'test.part',
  freshFor: 30_000,
  read: (_client, id: string) => part(id),
  partOf: ofBot,
});

/** Agents are named by the way to them: `sandbox/workspace/agent`. */
const agentAt = (path: string) => {
  const [sandbox = '', workspace = '', agent = ''] = path.split('/');
  return { sandbox, workspace, agent };
};
const readsPart = (part: string) => ({
  freshFor: 30_000,
  read: (_client: CmaWebClient, path: string) => owner(`${part} ${path}`),
});
const sandboxOf = defineRead({
  ...readsPart('sandbox'),
  name: 'sandbox.detail',
  about: (path) => ({ sandbox: agentAt(path).sandbox }),
});
const workspaceOf = defineRead({
  ...readsPart('workspace'),
  name: 'workspace.detail',
  about: (path) => ({ workspace: agentAt(path).workspace, sandbox: agentAt(path).sandbox }),
});
const agentOf = defineRead({ ...readsPart('agent'), name: 'agent.detail', about: agentAt });
const accessOf = defineRead({ ...readsPart('access'), name: 'test.access', partOf: agentAt });
const agents = defineRead({
  ...readsList,
  name: 'test.agents',
  without: (paths, isRefused) => paths.filter((path) => !isRefused(agentAt(path))),
});

const useDetailAndList = () => ({ detail: useRead(detail, 'b1'), list: useRead(all, 1) });
const useEverything = () => ({
  ...useDetailAndList(),
  owner: useRead(ownerOf, 'b1'),
  reads: useReadCache(),
});

setUpReads();
beforeEach(() => void part.mockReset().mockResolvedValue('part'));

async function refuse(
  { result }: { readonly result: { readonly current: ReturnType<typeof useDetailAndList> } },
  status = 403,
) {
  get.mockRejectedValue(failure(status));
  act(() => void result.current.detail.refresh());
  await tick();
  expect(result.current.detail).toMatchObject({ state: 'refused', status });
}

it('hides every read about a refused resource and its row, and asks nothing again', async () => {
  const view = open(useEverything);
  await tick();
  await refuse(view);
  expect(view.result.current.owner).toMatchObject({ state: 'refused', status: 403 });
  expect(view.result.current.list).toMatchObject({ state: 'ready', value: ['b2'], fresh: true });
  expect([get, owner, list].map(({ mock }) => mock.calls.length)).toEqual([2, 1, 1]);
});

it('does not let answers that are on their way undo a refusal', async () => {
  const view = open(useEverything);
  await tick();
  const lateOwner = deferred<string>();
  const lateList = deferred<readonly string[]>();
  owner.mockImplementationOnce(() => lateOwner.promise);
  list.mockImplementationOnce(() => lateList.promise);
  act(() => void view.result.current.owner.refresh());
  act(() => void view.result.current.list.refresh());
  await tick();
  await refuse(view);
  lateOwner.resolve('me');
  lateList.resolve(['b1', 'b2']);
  await tick();
  expect(view.result.current.owner).toMatchObject({ state: 'refused', status: 403 });
  expect(view.result.current.list).toMatchObject({ state: 'ready', value: ['b2'] });
  // The list was asked for before the refusal, so it does not contradict that.
  expect(get).toHaveBeenCalledTimes(2);
});

it('leaves the age and the last failure of a list alone', async () => {
  const view = open(useDetailAndList);
  await tick();
  list.mockRejectedValue(failure(503));
  act(() => void view.result.current.list.refresh());
  await tick(10_000);
  await refuse(view, 404);
  expect(view.result.current.list).toMatchObject({
    state: 'ready',
    value: ['b2'],
    fresh: false,
    problem: { error: { status: 503 } },
  });
});

it('hides the row on every page of a list, opened before or after the refusal', async () => {
  let page = 1;
  const view = open(() => ({ detail: useRead(detail, 'b1'), list: useRead(all, page) }));
  await tick();
  page = 2;
  list.mockResolvedValue(['b3', 'b1']);
  view.rerender();
  await tick();
  await refuse(view);
  expect(view.result.current.list).toMatchObject({ value: ['b3'] });
  page = 1;
  view.rerender();
  expect(view.result.current.list).toMatchObject({ value: ['b2'] });
  page = 3;
  list.mockResolvedValue(['b1', 'b4']);
  view.rerender();
  await tick();
  expect(view.result.current.list).toMatchObject({ state: 'ready', value: ['b4'] });
});

it('refuses related reads that open or poll after the refusal', async () => {
  let related = 'b2';
  const view = open(() => ({ ...useDetailAndList(), polled: useRead(polledOwner, related) }));
  await tick();
  await refuse(view);
  related = 'b1';
  view.rerender();
  await tick(60_000);
  expect(view.result.current.detail.state).toBe('refused');
  expect(view.result.current.polled.state).toBe('refused');
  expect(owner.mock.calls.filter(([id]) => id === 'b1')).toHaveLength(0);
});

it('does not show a refused value again when an outage follows, even much later', async () => {
  const first = open(useDetailAndList);
  const related = open(() => useRead(ownerOf, 'b1'));
  await tick();
  await refuse(first, 410);
  first.unmount();
  related.unmount();
  get.mockRejectedValue(failure(503));
  owner.mockRejectedValue(failure(503));
  await tick(10 * 60_000);

  const { result } = open(useEverything);
  const refusedByBoth = {
    detail: { state: 'refused', status: 410 },
    owner: { state: 'refused', status: 410 },
  };
  expect(result.current).toMatchObject(refusedByBoth);
  await tick(20_000);
  expect(result.current).toMatchObject(refusedByBoth);
  expect(result.current.list).toMatchObject({ value: ['b2'] });
});

it('says when an attempt to ask again about a refused resource brings no answer', async () => {
  const view = open(useEverything);
  await tick();
  await refuse(view);
  expect(view.result.current.detail).toMatchObject({ problem: undefined });
  get.mockRejectedValue(failure(503));
  act(() => void view.result.current.detail.refresh());
  await tick(10_000);
  expect(view.result.current.detail).toMatchObject({
    state: 'refused',
    status: 403,
    problem: { error: { status: 503 } },
  });
  // Nobody has asked on this page.
  expect(view.result.current.owner).toMatchObject({ state: 'refused', problem: undefined });
  act(() => void view.result.current.owner.refresh());
  await tick(10_000);
  expect(view.result.current.owner).toMatchObject({
    state: 'refused',
    status: 403,
    problem: { error: { status: 503 } },
  });
  await refuse(view);
  expect(view.result.current).toMatchObject({
    detail: { state: 'refused', problem: undefined },
    owner: { state: 'refused', problem: undefined },
  });
});

it('stays silent about an attempt to ask again that the app repeats by itself', async () => {
  const { result } = open(() => ({ detail: useRead(live, 'b1'), owner: useRead(ownerOf, 'b1') }));
  await tick();
  get.mockRejectedValue(failure(403));
  await tick(5_000);
  get.mockRejectedValue(failure(503));
  await tick(60_000);
  const silent = { state: 'refused', status: 403, asksAgain: true, problem: undefined };
  expect(result.current).toMatchObject({ detail: silent, owner: silent });
});

it('forgets what was read before the refusal', async () => {
  get.mockResolvedValue({ id: 'secret', busy: false });
  const view = open(useDetailAndList);
  await tick();
  await refuse(view);
  expect(JSON.stringify(app.cache.getQueriesData({}))).not.toContain('secret');
});

it('keeps refusals when the query cache is emptied', async () => {
  const view = open(useDetailAndList);
  await tick();
  await refuse(view);
  act(() => {
    void app.cache.invalidateQueries();
    void app.cache.resetQueries();
  });
  await tick();
  expect(view.result.current.detail.state).toBe('refused');
  view.unmount();
  app.cache.clear();
  get.mockImplementation(() => new Promise(() => undefined));
  const again = open(useDetailAndList);
  expect(again.result.current.detail.state).toBe('refused');
  await tick();
  expect(again.result.current.list).toMatchObject({ value: ['b2'] });
});

it('starts without refusals after another sign-in', async () => {
  const view = open(useDetailAndList);
  await tick();
  await refuse(view);
  get.mockResolvedValue(idle);
  await switchAccount(view.rerender);
  expect(view.result.current).toMatchObject({
    detail: { state: 'ready', value: idle },
    list: { value: ['b1', 'b2'] },
  });
});

it('starts without refusals with another API client, and has them again with the first', async () => {
  const view = open(useDetailAndList);
  await tick();
  await refuse(view);
  const { client } = app;
  app.client = { ...unavailableClient };
  get.mockResolvedValue(idle);
  view.rerender();
  expect(view.result.current.detail.state).toBe('loading');
  await tick();
  expect(view.result.current).toMatchObject({
    detail: { state: 'ready', value: idle },
    list: { value: ['b1', 'b2'] },
  });
  get.mockImplementation(() => new Promise(() => undefined));
  app.client = client;
  view.rerender();
  expect(view.result.current.detail.state).toBe('refused');
});

it('does not show what a command returned while the resource is refused', async () => {
  const view = open(useEverything);
  await tick();
  await refuse(view);
  get.mockImplementation(() => new Promise(() => undefined));
  owner.mockImplementation(() => new Promise(() => undefined));
  list.mockImplementation(() => new Promise(() => undefined));
  const { accept } = view.result.current.reads;
  act(() => {
    accept(detail, 'b1', busy);
    accept(ownerOf, 'b1', 'secret');
    accept(all, 1, ['b1', 'b2', 'b3']);
  });
  await tick();
  expect(view.result.current).toMatchObject({
    detail: { state: 'refused', status: 403 },
    owner: { state: 'refused', status: 403 },
    list: { state: 'ready', value: ['b2', 'b3'] },
  });
});

/** Refuses from now on, and notes after how many seconds the server was asked. */
function refuseFromNow(status: number) {
  const start = Date.now();
  const checks: number[] = [];
  get.mockImplementation(async () => {
    checks.push(Math.round((Date.now() - start) / 1_000));
    throw failure(status);
  });
  return checks;
}

it('goes on asking for a polled read that is refused, less and less often', async () => {
  const { result } = open(() => ({ detail: useRead(live, 'b1'), owner: useRead(ownerOf, 'b1') }));
  await tick();
  const checks = refuseFromNow(403);
  await tick(20 * 60_000);
  expect(result.current).toMatchObject({
    detail: { state: 'refused', status: 403, asksAgain: true, problem: undefined },
    owner: { state: 'refused', status: 403, asksAgain: true },
  });
  expect(checks).toEqual([5, 10, 25, 55, 115, 235, 475, 775, 1_075]);

  // A short denial heals by itself, also where only a part of the resource is shown.
  get.mockResolvedValue(idle);
  await tick(300_000);
  expect(result.current).toMatchObject({
    detail: { state: 'ready', value: idle },
    owner: { state: 'ready', value: 'me' },
  });
});

it('goes on asking for a refused read whose own page is closed', async () => {
  const page = open(() => useRead(live, 'b1'));
  await tick();
  const checks = refuseFromNow(404);
  await tick(5_000);
  page.unmount();
  const { result } = open(() => useRead(ownerOf, 'b1'));
  await tick(60_000);
  expect(result.current).toMatchObject({ state: 'refused', asksAgain: true });
  expect(checks).toEqual([5, 5, 15, 35]);
  get.mockResolvedValue(idle);
  await tick(120_000);
  expect(result.current).toMatchObject({ state: 'ready', value: 'me' });
});

it('asks once for all pages that show a part of the same refused resource', async () => {
  const page = open(() => useRead(live, 'b1'));
  await tick();
  const checks = refuseFromNow(403);
  await tick(5_000);
  page.unmount();
  const first = open(() => useRead(ownerOf, 'b1'));
  await tick(3_000);
  const second = open(() => useRead(partOf, 'b1'));
  await tick(57_000);
  expect(checks).toEqual([5, 5, 15, 35]);
  first.unmount();
  await tick(15_000);
  expect(checks).toEqual([5, 5, 15, 35, 75]);
  expect(second.result.current).toMatchObject({ state: 'refused', asksAgain: true });
});

it('starts with short pauses again when access returns and is refused once more', async () => {
  const { result } = open(() => useRead(live, 'b1'));
  await tick();
  expect(await refusedFor(60_000)).toEqual([0, 5, 20, 50]);
  get.mockResolvedValue(idle);
  await tick(62_000);
  expect(result.current).toMatchObject({ state: 'ready', value: idle });
  expect(await refusedFor(60_000)).toEqual([0, 5, 20, 50]);

  async function refusedFor(ms: number) {
    const checks = refuseFromNow(403);
    await tick(ms);
    return checks.map((at) => at - checks[0]!);
  }
});

it('does not count a cancelled attempt as a check of the refusal', async () => {
  get.mockRejectedValue(failure(403));
  open(() => useRead(live, 'b1'));
  await tick();
  get.mockReturnValueOnce(deferred<Bot>().promise);
  await tick(6_000);
  expect(get).toHaveBeenCalledTimes(2);
  await act(() => app.cache.cancelQueries());
  await tick(6_000);
  expect(get).toHaveBeenCalledTimes(3);
});

it.each([0, -1, Infinity, NaN])(
  'leaves the next check to the user when `every` is %s',
  async (ms) => {
    strangePause = ms;
    get.mockRejectedValue(failure(403));
    const { result } = open(() => useRead(strange, 'b1'));
    await tick(60 * 60_000);
    expect(get).toHaveBeenCalledOnce();
    expect(result.current).toMatchObject({ state: 'refused', asksAgain: false });
  },
);

it.each([
  ['the resource is gone for good', live, 410],
  ['the read plans nothing after a failure', untilFailure, 403],
  ['the read is not polled', unpolled, 403],
])('leaves the next check to the user when %s', async (_reason, spec, status) => {
  const { result } = open(() => ({ detail: useRead(spec, 'b1'), owner: useRead(ownerOf, 'b1') }));
  await tick();
  get.mockRejectedValue(failure(status));
  act(() => void result.current.detail.refresh());
  await tick();
  const asked = get.mock.calls.length;
  await tick(60 * 60_000);
  expect(get).toHaveBeenCalledTimes(asked);
  expect(result.current).toMatchObject({
    detail: { state: 'refused', status, asksAgain: false },
    owner: { state: 'refused', status, asksAgain: false },
  });
});

it('shows a refused read again when the user asks where only a part is shown', async () => {
  const { result } = open(useEverything);
  await tick();
  await refuse({ result });

  get.mockResolvedValue(idle);
  owner.mockResolvedValue('somebody else');
  let answered: Promise<boolean> | undefined;
  act(() => void (answered = result.current.owner.refresh()));
  await tick();
  await expect(answered).resolves.toBe(true);
  expect(result.current).toMatchObject({
    detail: { state: 'ready', value: idle },
    owner: { state: 'ready', value: 'somebody else' },
    list: { state: 'ready', value: ['b1', 'b2'] },
  });
  expect([get, owner, list].map(({ mock }) => mock.calls.length)).toEqual([3, 2, 2]);
});

it('never shows what was read before the refusal when access returns with fewer rights', async () => {
  const seen: unknown[] = [];
  const view = open(() => {
    const everything = useEverything();
    seen.push('value' in everything.owner ? everything.owner.value : everything.owner.state);
    return everything;
  });
  await tick();
  await refuse(view);
  seen.length = 0;
  get.mockResolvedValue(idle);
  owner.mockRejectedValue(failure(403));
  act(() => void view.result.current.detail.refresh());
  await tick();
  expect(seen).not.toContain('me');
  expect(view.result.current.owner).toMatchObject({ state: 'refused' });
});

it('checks the refused read when only a related page opens', async () => {
  const first = open(useDetailAndList);
  await tick();
  await refuse(first);
  first.unmount();
  get.mockResolvedValue(idle);
  const { result } = open(() => useRead(ownerOf, 'b1'));
  expect(result.current.state).toBe('refused');
  await tick();
  expect(result.current).toMatchObject({ state: 'ready', value: 'me' });
  expect(get).toHaveBeenCalledTimes(3);
});

it('asks a list again that was on its way when access returned', async () => {
  const view = open(useDetailAndList);
  await tick();
  await refuse(view);
  const before = deferred<readonly string[]>();
  list.mockImplementationOnce(() => before.promise);
  act(() => void view.result.current.list.refresh());
  await tick();
  get.mockResolvedValue(idle);
  act(() => void view.result.current.detail.refresh());
  await tick();
  before.resolve(['b2']);
  await tick(1_000);
  expect(view.result.current.list).toMatchObject({ value: ['b1', 'b2'] });
});

it('asks a refused resource again as long as later lists still name it, ever less often', async () => {
  const page = open(useDetailAndList);
  await tick();
  await refuse(page, 404);
  page.unmount();
  const start = Date.now();
  const checks: number[] = [];
  get.mockImplementation(async () => {
    checks.push(Math.round((Date.now() - start) / 1_000));
    throw failure(404);
  });

  // The lists name a resource whose own read is still refused. The row stays hidden.
  const lists = open(() => [useRead(polledList, 1), useRead(polledList, 2)]);
  await tick(20 * 60_000);
  expect(lists.result.current).toMatchObject([{ value: ['b2'] }, { value: ['b2'] }]);
  const gaps = checks.slice(1).map((time, index) => time - checks[index]!);
  expect(checks[0]).toBeLessThanOrEqual(5);
  expect(gaps.slice(0, 5).every((gap, index) => gap >= 10 * 2 ** index)).toBe(true);
  expect(Math.max(...gaps)).toBeLessThanOrEqual(310);
  expect(checks.length).toBeLessThanOrEqual(9);

  get.mockResolvedValue(idle);
  await tick(310_000);
  expect(lists.result.current).toMatchObject([{ value: ['b1', 'b2'] }, { value: ['b1', 'b2'] }]);
});

it.each([
  ['the resource is gone for good', 410, ['b1', 'b2']],
  ['later lists no longer name it', 404, ['b2']],
])('does not ask again when %s', async (_reason, status, later) => {
  const view = open(() => ({ detail: useRead(unpolled, 'b1'), list: useRead(polledList, 1) }));
  await tick();
  list.mockResolvedValue(later);
  await refuse(view, status);
  await tick(10 * 60_000);
  expect(get).toHaveBeenCalledTimes(2);
  expect(view.result.current.list).toMatchObject({ value: ['b2'] });
});

const useHierarchy = () => ({
  sandbox: useRead(sandboxOf, 's1/w1/a1'),
  workspace: useRead(workspaceOf, 's1/w1/a1'),
  agent: useRead(agentOf, 's1/w1/a1'),
  elsewhere: useRead(agentOf, 's2/w2/a2'),
  list: useRead(agents, 1),
});
const calls = (path: string) => owner.mock.calls.filter(([asked]) => asked === path).length;

it('keeps an Agent that is shared without its Sandbox', async () => {
  list.mockResolvedValue(['s1/w1/a1', 's2/w2/a2']);
  const { result } = open(useHierarchy);
  await tick();
  owner.mockImplementation(async (asked) => {
    if (asked.startsWith('sandbox')) throw failure(404);
    return 'me';
  });
  act(() => void result.current.sandbox.refresh());
  await tick();
  expect(result.current).toMatchObject({
    sandbox: { state: 'refused', status: 404 },
    workspace: { state: 'ready', fresh: true },
    agent: { state: 'ready', fresh: true },
    list: { value: ['s1/w1/a1', 's2/w2/a2'], fresh: true },
  });
  // The server was asked again about what lies inside, but not about anything else.
  expect(['workspace s1/w1/a1', 'agent s1/w1/a1', 'agent s2/w2/a2'].map(calls)).toEqual([2, 2, 1]);
  expect(list).toHaveBeenCalledTimes(2);
});

it('keeps an Agent in a refused Sandbox unconfirmed while the server cannot answer', async () => {
  list.mockResolvedValue(['s1/w1/a1', 's2/w2/a2']);
  const { result } = open(() => ({ ...useHierarchy(), access: useRead(accessOf, 's1/w1/a1') }));
  await tick();
  owner.mockImplementation(async (asked) => {
    throw failure(asked.startsWith('sandbox') ? 404 : 503);
  });
  act(() => void result.current.sandbox.refresh());
  await tick();
  const unconfirmed = { state: 'ready', value: 'me', fresh: false };
  expect(result.current).toMatchObject({
    sandbox: { state: 'refused', status: 404 },
    agent: unconfirmed,
    access: unconfirmed,
    elsewhere: { state: 'ready' },
    list: { value: ['s1/w1/a1', 's2/w2/a2'] },
  });
  await tick(54_000);
  expect(result.current).toMatchObject({ agent: unconfirmed, access: unconfirmed });
});

it('hides an Agent that was visible only through a refused Sandbox', async () => {
  list.mockResolvedValue(['s1/w1/a1', 's2/w2/a2']);
  const { result } = open(useHierarchy);
  await tick();
  const answer = deferred<string>();
  owner.mockImplementation((asked) =>
    asked.startsWith('agent') ? answer.promise : Promise.reject(failure(404)),
  );
  act(() => void result.current.sandbox.refresh());
  await tick();
  expect(result.current).toMatchObject({
    sandbox: { state: 'refused' },
    workspace: { state: 'refused' },
    agent: { state: 'ready', fresh: false },
  });
  answer.reject(failure(404));
  await tick();
  expect(result.current).toMatchObject({
    agent: { state: 'refused', status: 404 },
    elsewhere: { state: 'ready' },
    list: { value: ['s2/w2/a2'] },
  });
  expect(calls('sandbox s1/w1/a1')).toBe(2);
  expect(calls('agent s1/w1/a1')).toBeLessThanOrEqual(3);
});

it('does not touch what is around a refused resource', async () => {
  list.mockResolvedValue(['s1/w1/a1', 's2/w2/a2']);
  const { result } = open(useHierarchy);
  await tick();
  owner.mockRejectedValue(failure(403));
  act(() => void result.current.agent.refresh());
  await tick();
  expect(result.current).toMatchObject({
    sandbox: { state: 'ready' },
    workspace: { state: 'ready' },
    agent: { state: 'refused' },
    list: { value: ['s2/w2/a2'] },
  });
  expect(list).toHaveBeenCalledOnce();
});

it('refuses only the part when a part of a resource is refused', async () => {
  part.mockRejectedValue(failure(403));
  const { result } = open(() => ({
    ...useEverything(),
    part: useRead(partOf, 'b1'),
    otherPart: useRead(partOf, 'b2'),
  }));
  await tick();
  part.mockResolvedValue('part');
  act(() => void result.current.otherPart.refresh());
  await tick();
  expect(result.current).toMatchObject({
    part: { state: 'refused', status: 403 },
    otherPart: { state: 'ready' },
    detail: { state: 'ready' },
    owner: { state: 'ready' },
    list: { value: ['b1', 'b2'] },
  });
  act(() => void result.current.part.refresh());
  await tick();
  expect(result.current.part).toMatchObject({ state: 'ready', value: 'part' });
  expect([get, owner, list].map(({ mock }) => mock.calls.length)).toEqual([1, 1, 1]);
});

it('checks the resource when one of its parts is refused, unless that was just confirmed', async () => {
  let opened = false;
  part.mockRejectedValue(failure(403));
  const view = open(() => ({
    ...useEverything(),
    part: useRead(partOf, opened ? 'b1' : 'b9'),
  }));
  await tick();
  opened = true;
  view.rerender();
  await tick();
  expect(view.result.current.part.state).toBe('refused');
  expect([get, owner, list].map(({ mock }) => mock.calls.length)).toEqual([1, 1, 1]);

  part.mockResolvedValue('part');
  act(() => void view.result.current.part.refresh());
  await tick(10_000);
  part.mockRejectedValue(failure(403));
  get.mockRejectedValue(failure(404));
  act(() => void view.result.current.part.refresh());
  await tick();
  expect(view.result.current).toMatchObject({
    detail: { state: 'refused', status: 404 },
    owner: { state: 'refused', status: 404 },
    list: { value: ['b2'] },
  });
  // The refusal of the resource hides its other parts as well. Nobody has to ask about them.
  expect([get, owner, list].map(({ mock }) => mock.calls.length)).toEqual([2, 1, 1]);

  // The part stays refused, but that is not news.
  act(() => void view.result.current.part.refresh());
  await tick(50_000);
  expect(get).toHaveBeenCalledTimes(2);

  // As soon as the resource is there again, so is each part that the account may see.
  get.mockResolvedValue(idle);
  part.mockResolvedValue('new part');
  owner.mockResolvedValue('you');
  act(() => void view.result.current.detail.refresh());
  await tick();
  expect(view.result.current).toMatchObject({
    detail: { state: 'ready' },
    part: { state: 'ready', value: 'new part' },
    owner: { state: 'ready', value: 'you' },
    list: { value: ['b1', 'b2'] },
  });
  expect([get, owner, list].map(({ mock }) => mock.calls.length)).toEqual([3, 2, 2]);
});

it('checks the resource at the next refusal of a part, if the first one came too soon for that', async () => {
  const { result } = open(() => ({ detail: useRead(unpolled, 'b1'), part: useRead(partOf, 'b1') }));
  part.mockRejectedValue(failure(404));
  await tick();
  // The resource was still there at the first refusal. Access to it ended right after that.
  get.mockRejectedValue(failure(404));
  await tick(60_000);
  expect(get).toHaveBeenCalledOnce();
  expect(result.current).toMatchObject({ detail: { value: idle }, part: { state: 'refused' } });

  act(() => void result.current.part.refresh());
  await tick();
  expect(get).toHaveBeenCalledTimes(2);
  expect(result.current.detail).toMatchObject({ state: 'refused', status: 404 });
  expect(result.current.detail).not.toHaveProperty('value');
});

it('does not check the resource when a refused part cannot be reached', async () => {
  const { result } = open(() => ({ detail: useRead(unpolled, 'b1'), part: useRead(partOf, 'b1') }));
  part.mockRejectedValueOnce(failure(404)).mockRejectedValue(failure(422));
  await tick(60_000);
  act(() => void result.current.part.refresh());
  await tick();
  expect(part).toHaveBeenCalledTimes(2);
  expect(get).toHaveBeenCalledOnce();
});

it('hides a part with its resource, and reads it anew when access returns', async () => {
  const seen: unknown[] = [];
  const view = open(() => {
    const everything = { ...useEverything(), part: useRead(partOf, 'b1') };
    seen.push('value' in everything.part ? everything.part.value : everything.part.state);
    return everything;
  });
  await tick();
  expect(view.result.current.part).toMatchObject({ state: 'ready', value: 'part' });
  await refuse(view);
  expect(view.result.current.part).toMatchObject({ state: 'refused', status: 403 });

  seen.length = 0;
  get.mockResolvedValue(idle);
  const next = deferred<string>();
  part.mockImplementation(() => next.promise);
  act(() => void view.result.current.detail.refresh());
  await tick();
  expect(view.result.current).toMatchObject({
    detail: { state: 'ready' },
    part: { state: 'loading' },
  });
  next.resolve('new part');
  await tick();
  expect(view.result.current.part).toMatchObject({ state: 'ready', value: 'new part' });
  expect(seen).not.toContain('part');
});

it('does not refuse the resource when the way to it does not count for others', async () => {
  owner.mockRejectedValue(failure(404));
  const { result } = open(() => ({
    ...useDetailAndList(),
    link: useRead(shareLink, 'link-to-b1'),
  }));
  await tick();
  expect(result.current).toMatchObject({
    link: { state: 'refused', status: 404 },
    detail: { state: 'ready' },
    list: { value: ['b1', 'b2'] },
  });
});

it('shows a second component at once that the read is refused', async () => {
  const view = open(useDetailAndList);
  await tick();
  await refuse(view);
  const second = open(() => useRead(detail, 'b1'));
  expect(second.result.current.state).toBe('refused');
});
