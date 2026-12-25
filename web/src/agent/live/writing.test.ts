import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { tabStorage } from '../../state/persisted';
import { agentTransportJournal } from '../transport/journal';
import { inputService, refusal, STARTED_AT, VIEWER } from './inputService.fixture';
import { onScreen } from './input';
import { confirmed, openLive } from './openLive.fixture';

beforeEach(() => {
  sessionStorage.clear();
  vi.useFakeTimers({ now: STARTED_AT });
  vi.spyOn(Math, 'random').mockReturnValue(0.5);
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});
const settle = (ms = 0) => vi.advanceTimersByTimeAsync(ms);

/** An open Agent with a page where a person can write. */
async function open(service = inputService(), write = true) {
  const opened = openLive(service.connect(), VIEWER);
  const { live } = opened;
  const box = { text: '' };
  const requireAccess = vi.fn(async () => {});
  const page = {
    requireAccess,
    onRecordUnreadable: () => {},
    onRecordUnsaved: () => {},
    restore(text: string) {
      if (box.text) return false;
      box.text = text;
      return true;
    },
  };
  let closePage = write ? live.write(page) : () => {};
  await settle(1000);
  const input = () => live.snapshot().input;
  return {
    ...{ ...opened, service, box, requireAccess, input },
    openPage: () => void (closePage = live.write(page)),
    closePage: () => closePage(),
    /** What the page says about each message that does not wait in the list. */
    shown: () =>
      onScreen(input()).others.map(({ text, delivery }) => `${text} (${delivery.phase})`),
    waiting: () => onScreen(input()).waiting.map(({ text }) => text),
    posts: () => service.requests.filter(({ request }) => request.startsWith('POST')),
  };
}
const records = () => Object.keys(sessionStorage).filter((key) => key.includes(':messages:'));

describe('an open conversation', () => {
  it('has a message from the press until the server says how it ended', async () => {
    const page = await open();
    expect(page.input()).toMatchObject({ blocked: undefined, messages: [] });
    expect(page.live.messages!.send('Hello')).toBe(true);
    expect(page.shown()).toEqual(['Hello (sending)']);
    await settle();
    expect(page.service.received()).toEqual(['Hello (queued)']);
    await settle(3000);
    expect(page.waiting()).toEqual(['Hello']);
    const [command] = page.service.admitted;
    page.service.start(command!);
    await settle(3000);
    expect([page.shown(), page.waiting()]).toEqual([[], []]);
    page.service.finish(command!);
    await settle(60_000);
    expect(page.input().messages).toEqual([]);
    expect(page.posts()).toHaveLength(1);
  });

  it('shows what waits from elsewhere, and what needs a look', async () => {
    const service = inputService();
    service.admitElsewhere('Later');
    service.park(service.admitElsewhere('Risky'));
    const page = await open(service);
    expect(page.waiting()).toEqual(['Later']);
    expect(page.input().messages).toContainEqual(
      expect.objectContaining({
        delivery: { phase: 'accepted', commandId: 'cmd_2', notice: 'review' },
      }),
    );
  });

  it('writes nothing when the message box is locked while the page is left', async () => {
    const page = await open();
    page.live.messages!.send('Hello');
    await settle(3000);
    expect(page.waiting().concat(page.shown())).toHaveLength(1);
    const write = vi.spyOn(Storage.prototype, 'setItem');
    const forget = vi.spyOn(Storage.prototype, 'removeItem');
    page.live.block('checking-access');
    expect(page.input().blocked).toBe('checking-access');
    page.live.block(undefined);
    expect(write).not.toHaveBeenCalled();
    expect(forget).not.toHaveBeenCalled();
  });

  it('gives the text back if the person may not write', async () => {
    const page = await open();
    page.requireAccess.mockRejectedValue(new Error('Nothing left to spend.'));
    page.live.messages!.send('Hello');
    await settle();
    expect(page.box.text).toBe('Hello');
    expect(page.input().messages).toMatchObject([
      { delivery: { phase: 'refused', reason: 'Nothing left to spend.' } },
    ]);
    expect(page.posts()).toEqual([]);
  });

  it('takes no message while the page says why, or while a Stop is on its way', async () => {
    const service = inputService();
    service.start(service.admitElsewhere('First'));
    const page = await open(service);
    page.live.block('sandbox');
    expect(page.input().blocked).toBe('sandbox');
    expect(page.live.messages!.send('Hello')).toBe(false);
    page.live.block(undefined);
    const end = page.live.requestStop({ type: 'pressed', target: page.live.running! })!;
    expect(page.input().blocked).toBe('stopping');
    end({});
    expect(page.input().blocked).toBeUndefined();
    page.live.update((state) => ({ ...state, restarting: true }) as typeof state);
    expect(page.input().blocked).toBe('loading');
  });

  it('keeps an accepted message while nobody can read the conversation', async () => {
    const page = await open();
    page.live.messages!.send('Hello');
    await settle(3000);
    page.service.state.offline = true;
    page.service.start(page.service.admitted[0]!);
    page.live.reload();
    await settle(3000);
    expect(page.input().messages).toHaveLength(1);
    page.service.state.offline = false;
    page.live.reload();
    await settle(60_000);
    expect([page.shown(), page.waiting()]).toEqual([[], []]);
  });
});

it('finds a message on the older protocol by its key, and sends it again only under that key', async () => {
  const page = await open(inputService('v1'));
  const sent = () => page.service.requests.filter(({ request }) => /: send$/.test(request));
  const asked = () => page.posts().filter(({ request }) => request.endsWith('/agui/run/receipt'));
  page.service.answers.push(
    { admitted: false, heard: 'connection lost' },
    { admitted: true, heard: 'connection lost' },
  );
  page.live.messages!.send('Hello');
  await settle();
  // The page has looked for it once. Whether it goes out again is for the person to decide.
  expect(page.shown()).toEqual(['Hello (unconfirmed)']);
  expect(asked()).toHaveLength(1);
  await settle(60_000);
  expect(sent()).toHaveLength(1);
  void page.live.messages!.act(page.input().messages[0]!.id, 'asked');
  await settle(1000);
  expect(sent().map(({ key }) => key)).toEqual(['key-1', 'key-1']);
  expect(asked().map(({ key }) => key)).toEqual(['key-1', 'key-1', 'key-1']);
  // The server has it now. In this protocol it names a message only once the Agent has started it.
  const notStarted = 'CMA has this message, but the Agent has not started it yet.';
  expect(page.input().messages).toMatchObject([
    { delivery: { phase: 'unconfirmed', reason: notStarted } },
  ]);
  expect(page.service.received()).toEqual(['Hello (queued)']);
  // This protocol has no list of what waits.
  expect(page.waiting()).toEqual([]);
  const paths = page.service.requests.map(({ request }) => request);
  expect(paths.filter((request) => /queued-inputs|command-reviews/.test(request))).toEqual([]);
});

describe('a message that interrupts', () => {
  async function running() {
    const service = inputService();
    service.start(service.admitElsewhere('First'));
    return open(service);
  }

  it('is the Stop of the running response', async () => {
    const page = await running();
    const request = await page.live.interruption(page.live.running!);
    expect(request).toMatchObject({ kind: 'interrupt', responseId: 'resp_1', turn: 1 });
    page.live.messages!.send('Do this', request);
    expect(page.live.snapshot().stop).toMatchObject({ phase: 'sending', withMessage: true });
    // It is the message itself that is on its way, and not a Stop that it has to wait for.
    expect(page.input().blocked).toBeUndefined();
    await settle();
    expect(page.live.snapshot().stop).toMatchObject({ phase: 'stopping', withMessage: true });
    expect(page.input().messages).toMatchObject([{ delivery: { phase: 'accepted' } }]);
  });

  it('leaves the response as it was if it does not arrive', async () => {
    const page = await running();
    const refused = refusal(422, 'capability_unsupported');
    page.service.state.interruptions.push({ admitted: false, heard: refused });
    page.live.messages!.send('Do this', await page.live.interruption(page.live.running!));
    await settle();
    expect(page.live.snapshot().stop).toEqual({ phase: 'ready' });
    expect(page.box.text).toBe('Do this');
  });

  it('still stops it after a reload', async () => {
    const page = await running();
    page.live.messages!.send('Do this', await page.live.interruption(page.live.running!));
    await settle();
    page.closePage();
    page.close();
    const again = await open(page.service);
    expect(again.live.snapshot().stop).toMatchObject({ phase: 'stopping', withMessage: true });
  });
});

it('takes a steering message of an earlier version out of the record of Stop', async () => {
  const service = inputService();
  service.start(service.admitElsewhere('First'));
  const journal = agentTransportJournal(tabStorage(), VIEWER, 'agt_1');
  journal.select(true);
  const command = { type: 'steer', text: 'Look here first' } as const;
  journal.retainControl({
    key: 'old-key',
    responseId: 'resp_1',
    body: { turn_sequence: 1, expected_agent_revision: 1, command },
    commandId: null,
  });
  const page = await open(service);
  expect(page.input().messages).toMatchObject([{ id: 'old-key', text: 'Look here first' }]);
  // Rendering reads the copy in memory. With the message still in it, Stop would seem unanswered.
  expect(journal.saved.readControl()).toBeNull();
});

describe('a page', () => {
  it('that nobody can write on leaves the records of this tab alone', async () => {
    const page = await open(undefined, false);
    expect(page.input().blocked).toBe('loading');
    expect(page.live.messages).toBeUndefined();
    expect(records()).toEqual([]);
  });

  it('has its messages at once when it opens again, and nothing is sent twice', async () => {
    const page = await open();
    page.service.answers.push({ admitted: true, heard: 'nothing' });
    page.live.messages!.send('Hello');
    await settle();
    page.closePage();
    expect(page.input()).toMatchObject({ blocked: 'loading', messages: [] });
    page.openPage();
    expect(page.shown()).toMatchObject([expect.stringMatching(/^Hello/)]);
    await settle(5000);
    expect(page.posts().map(({ request }) => request.split('/').at(-1))).toEqual([
      'responses',
      'receipt',
    ]);
    expect(page.service.received()).toEqual(['Hello (queued)']);
  });

  it('waits for a time that the server named for the list, also after it was left', async () => {
    const service = inputService();
    const page = await open(service);
    page.live.messages!.send('Hello');
    await settle(3000);
    service.state.list = async () => refusal(429, 'rate_limited', 60);
    page.live.readListAgain();
    await settle();
    const asked = () =>
      service.requests.filter(({ request }) => /queued-inputs|commands\//.test(request)).length;
    const before = asked();
    page.closePage();
    await settle(1000);
    page.openPage();
    await settle(58_000);
    expect(asked()).toBe(before);
    // Up to a second later than named, so that not every page asks at once.
    await settle(2500);
    expect(asked()).toBeGreaterThan(before);
  });

  it('asks nothing while it is hidden, and once when somebody looks again', async () => {
    const page = await open();
    page.live.messages!.send('Hello');
    await settle();
    page.live.permit({ ...confirmed, hidden: true });
    await settle(100);
    const before = page.service.requests.length;
    await settle(600_000);
    expect(page.service.requests).toHaveLength(before);
    page.live.permit(confirmed);
    await settle();
    expect(page.service.requests.length).toBeGreaterThan(before);
  });

  it('shows nothing any more once another account has answered', async () => {
    const page = await open();
    page.live.messages!.send('Hello');
    await settle();
    page.service.state.viewer = 'mallory';
    page.live.messages!.send('Secret');
    await settle();
    expect(page.input().messages).toEqual([]);
    expect(page.live.messages).toBeUndefined();
    expect(page.live.snapshot().state.status).toBe('error');
    expect(page.service.received()).toEqual(['Hello (queued)']);
  });
});
