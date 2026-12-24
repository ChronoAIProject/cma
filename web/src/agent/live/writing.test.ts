import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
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
    expect(page.input().messages.at(-1)).toMatchObject({ delivery: { notice: 'review' } });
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

describe('a message that interrupts', () => {
  async function running() {
    const service = inputService();
    service.start(service.admitElsewhere('First'));
    return open(service);
  }

  it('is the Stop of the running response', async () => {
    const page = await running();
    const request = await page.live.interruption();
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
    page.live.messages!.send('Do this', await page.live.interruption());
    await settle();
    expect(page.live.snapshot().stop).toEqual({ phase: 'ready' });
    expect(page.box.text).toBe('Do this');
  });

  it('still stops it after a reload', async () => {
    const page = await running();
    page.live.messages!.send('Do this', await page.live.interruption());
    await settle();
    page.closePage();
    page.close();
    const again = await open(page.service);
    expect(again.live.snapshot().stop).toMatchObject({ phase: 'stopping', withMessage: true });
  });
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
