import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ApiError } from '@cma/client';
import { conversationFromTranscript, type ConversationState } from '../agent/conversation';
import { attachmentMessage } from '../agent/attachments';
import { messageView, onScreen } from '../agent/live/input';
import {
  inputService,
  refusal,
  STARTED_AT,
  VIEWER,
  type InputService,
} from '../agent/live/inputService.fixture';
import { clearAgentTransport } from '../agent/transport/journal';
import { changeSignIn } from '../state/signIn';
import { SharedAgentInput } from './SharedAgentInput';

beforeEach(() => {
  sessionStorage.clear();
  vi.useFakeTimers({ now: STARTED_AT });
});
afterEach(() => void vi.useRealTimers());

const settle = (ms = 0) => vi.advanceTimersByTimeAsync(ms);

function sharedService(protocol: 'v2' | 'v1' = 'v2') {
  const service = inputService(protocol);
  service.state.shared = true;
  return service;
}

/** One page. Everything but the tab's storage is new in the next one. */
async function openPage(service: InputService, viewerId = VIEWER, mayWrite = true, visible = true) {
  const web = service.connect();
  const access = { requireAccess: vi.fn(async () => {}), onAccessDoubt: vi.fn() };
  if (!mayWrite) access.requireAccess.mockRejectedValue(new Error('No right to write.'));
  const input = new SharedAgentInput(
    { web, client: web.resourceViews!, agentId: 'agt_1', viewerId },
    access,
  );
  let conversation: ConversationState | undefined;
  const look = async (now: boolean) => {
    visible = now;
    input.update({ visible, mayWrite, conversation }, access);
    await settle();
  };
  const show = async (activeRunId?: string) => {
    const transcript = conversationFromTranscript(await web.readAgentTranscript('agt_1'));
    conversation = { ...transcript, activeRunId };
    await look(visible);
  };
  await show();
  input.connect();
  await settle();
  const messages = () => onScreen(input.snapshot().messages).others;
  return {
    web,
    input,
    access,
    show,
    look,
    messages,
    box: () => input.snapshot().box,
    lines: () =>
      messages().map((message) => {
        const { status, text } = messageView(input.snapshot().messages, message, Date.now());
        return [message.text, status, ...(text ? [text] : [])].join(': ');
      }),
    async write(text: string) {
      input.setContent(text);
      const taken = vi.fn(() => input.setContent((now) => (now === text ? '' : now)));
      const [open] = input.begin();
      if (!open) input.send(text, taken);
      else void open(new AbortController().signal).then((is) => is && input.send(text, taken));
      await settle();
      return taken;
    },
    async act(action: Parameters<typeof input.act>[1], position = 0) {
      input.act(messages()[position]!.id, action);
      await settle();
    },
  };
}
const posts = (service: InputService) =>
  service.requests.filter(({ request }) => /POST .*\/(responses|input)$/.test(request));

it('sends a message once through the newer protocol and ends its line when its own turn starts', async () => {
  const service = sharedService();
  const page = await openPage(service);
  await page.write('Hello');
  expect(page.box().content).toBe('');
  expect(page.lines()).toEqual(['Hello: Sent']);
  expect(posts(service)).toMatchObject([
    { request: 'POST /api/v2/agents/agt_1/responses', body: { input: 'Hello' } },
  ]);

  // Somebody else sends the same text, and it runs first.
  const other = service.admitElsewhere('Hello');
  service.start(other);
  service.finish(other);
  await page.show();
  expect(page.lines()).toEqual(['Hello: Sent']);

  service.start(service.admitted[0]!);
  service.finish(service.admitted[0]!);
  await page.show();
  expect(page.lines()).toEqual([]);
  expect(posts(service)).toHaveLength(1);
});

it('repeats the same request for a person only, and a corrected text is a message of its own', async () => {
  const service = sharedService();
  const page = await openPage(service);
  service.answers.push({ admitted: false, heard: 'connection lost' });
  await page.write('Hello');
  expect(page.lines()[0]).toMatch(/^Hello: Awaiting confirmation: /);
  expect(page.box().content).toBe('');
  await settle(120_000);
  expect(posts(service)).toHaveLength(1);

  await page.write('Hello!');
  expect(service.received()).toEqual(['Hello! (queued)']);
  await page.act('asked');
  expect(service.received()).toEqual(['Hello! (queued)', 'Hello (queued)']);
  const [first, second, third] = posts(service);
  expect(third).toMatchObject({ key: first!.key, body: first!.body });
  expect(second!.key).not.toBe(first!.key);
});

it('finds a message whose answer was lost after a page load, for the same account only', async () => {
  const service = sharedService();
  const page = await openPage(service);
  service.answers.push({ admitted: true, heard: 'nothing' });
  await page.write('Hello');
  page.input.close();

  const next = await openPage(service);
  expect(next.lines()).toEqual(['Hello: Sent']);
  expect(posts(service)).toHaveLength(1);
  next.input.close();

  service.state.viewer = 'bob';
  const other = await openPage(service, 'bob');
  expect(other.lines()).toEqual([]);
});

it('still finds out that a message arrived when the person may only read by now', async () => {
  const service = sharedService();
  const page = await openPage(service);
  service.answers.push({ admitted: true, heard: 'nothing' });
  await page.write('Hello');
  page.input.close();
  const reader = await openPage(service, VIEWER, false);
  expect(reader.lines()).toEqual(['Hello: Sent']);
  expect(posts(service)).toHaveLength(1);
});

it('looks for a lost answer when somebody sees the page, not before', async () => {
  const service = sharedService();
  const page = await openPage(service);
  service.answers.push({ admitted: true, heard: 'nothing' });
  await page.write('Hello');
  page.input.close();

  const before = service.requests.length;
  const next = await openPage(service, VIEWER, true, false);
  await settle(600_000);
  const asked = () =>
    service.requests
      .slice(before)
      .map(({ request }) => /receipt$|\/commands\//.exec(request)?.[0])
      .filter(Boolean);
  expect(asked()).toEqual([]);
  expect(next.lines()[0]).toMatch(/^Hello: Awaiting confirmation/);
  await next.look(true);
  expect(asked()).toEqual(['receipt', '/commands/']);
  expect(next.lines()).toEqual(['Hello: Sent']);
  expect(posts(service)).toHaveLength(1);
});

it('looks for it again each time the page is back, until somebody knows', async () => {
  const service = sharedService();
  const page = await openPage(service);
  service.answers.push({ admitted: true, heard: 'connection lost' });
  // The network is back later than the page.
  const noAnswer = () => Promise.resolve(refusal(503, 'response_unavailable'));
  service.state.lookups.push(noAnswer, noAnswer);
  await page.write('Hello');
  await page.look(false);
  await page.look(true);
  expect(page.lines()[0]).toMatch(/^Hello: Awaiting confirmation/);
  // Any other change of the page is no reason to ask.
  await page.look(true);
  expect(page.lines()[0]).toMatch(/^Hello: Awaiting confirmation/);
  await page.look(false);
  await page.look(true);
  expect(page.lines()).toEqual(['Hello: Sent']);
  expect(posts(service)).toHaveLength(1);
});

it('looks for it only after the time that the server named, however often the page is back', async () => {
  const service = sharedService();
  const page = await openPage(service);
  service.answers.push({ admitted: true, heard: 'connection lost' });
  service.state.lookups.push(() => Promise.resolve(refusal(429, 'rate_limited', 60)));
  await page.write('Hello');
  const lookups = () => service.requests.filter(({ request }) => /receipt$/.test(request)).length;
  expect(lookups()).toBe(1);
  for (let back = 0; back < 3; back += 1) {
    await page.look(false);
    await settle(10_000);
    await page.look(true);
  }
  expect(lookups()).toBe(1);
  expect(page.lines()[0]).toMatch(/^Hello: Awaiting confirmation/);
  await settle(29_999);
  expect(lookups()).toBe(1);
  await settle(1);
  expect(lookups()).toBe(2);
  expect(page.lines()).toEqual(['Hello: Sent']);
  expect(posts(service)).toHaveLength(1);
});

it('keeps the line of a message that ran until the page has read the conversation', async () => {
  const service = sharedService();
  const page = await openPage(service);
  await page.write('Hello');
  await page.look(false);
  service.start(service.admitted[0]!);
  service.finish(service.admitted[0]!);
  // The computer was asleep. The status is there at once, the live updates come later.
  await page.look(true);
  await settle(10_000);
  expect(page.lines()).toEqual(['Hello: Sent']);
  await page.show();
  expect(page.lines()).toEqual([]);
});

it('gives a refused text back without touching what is being written', async () => {
  const service = sharedService();
  const page = await openPage(service);
  service.answers.push({ admitted: false, heard: refusal(422, 'invalid_response_input') });
  await page.write('Hello');
  expect(page.box().content).toBe('Hello');
  expect(page.lines()[0]).toMatch(/^Hello: Not sent/);

  // Sending the box again settles the line.
  await page.write('Hello');
  expect(page.lines()).toEqual(['Hello: Sent']);

  let answer!: (response: Response) => void;
  service.answers.push({
    admitted: false,
    heard: new Promise((resolve) => {
      answer = resolve;
    }),
  });
  await page.write('Second');
  page.input.setContent('Another thought');
  answer(refusal(422, 'invalid_response_input'));
  await settle();
  expect(page.box().content).toBe('Another thought');
  expect(page.lines()[1]).toMatch(/^Second: Not sent/);
  await page.act('returned', 1);
  expect(page.box().content).toBe('Another thought');
  page.input.setContent('');
  await page.act('returned', 1);
  expect(page.box().content).toBe('Second');
});

it('offers a refused text again after a page load, although the box is empty then', async () => {
  const service = sharedService();
  const page = await openPage(service);
  service.answers.push({ admitted: false, heard: refusal(422, 'invalid_response_input') });
  await page.write('Hello');
  page.input.close();
  const next = await openPage(service);
  expect(next.box().content).toBe('');
  await next.act('returned');
  expect(next.box().content).toBe('Hello');
});

it('gives the files of a refused message back', async () => {
  const service = sharedService();
  const page = await openPage(service);
  service.answers.push({ admitted: false, heard: refusal(422, 'invalid_response_input') });
  const file = { path: '/home/attachments/agt_1/att_1/plan.pdf', size: 12, mediaType: 'a/pdf' };
  const text = attachmentMessage('Read this', [
    {
      key: 'one',
      status: 'ready',
      description: { name: 'plan.pdf', size: 12, mediaType: 'a/pdf' },
      uploaded: file,
    },
  ]);
  const sent = vi.fn();
  page.input.send(text, sent);
  await settle();
  expect(sent).toHaveBeenCalledOnce();
  const { content, attachments } = page.box();
  expect(content).toBe('Read this');
  expect(attachments).toMatchObject([{ status: 'ready', uploaded: file }]);
  expect(attachmentMessage(content, attachments)).toBe(text);
});

it('keeps the text in the box if the tab cannot save the message', async () => {
  const service = sharedService();
  const page = await openPage(service);
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new Error('QuotaExceededError');
  });
  const taken = await page.write('Hello');
  vi.restoreAllMocks();
  expect(taken).not.toHaveBeenCalled();
  expect(page.box().content).toBe('Hello');
  expect(page.input.snapshot().error).toBe('Nothing was sent, because this browser can’t save it.');
  expect(posts(service)).toEqual([]);
});

it('says so if the messages that the tab had saved cannot be read', async () => {
  const service = sharedService();
  const first = await openPage(service);
  await first.write('Hello');
  first.input.close();
  const record = Object.keys(sessionStorage).find((key) => key.includes(':messages:'))!;
  sessionStorage.setItem(record, '{');
  const page = await openPage(service);
  expect(page.lines()).toEqual([]);
  expect(page.input.snapshot().error).toBe(
    'Messages saved in this browser could not be read. Check the conversation before you send again.',
  );
  // The next message can go out, and the record is whole again.
  await page.write('Next');
  expect(page.input.snapshot().error).toBeUndefined();
  page.input.close();
  expect((await openPage(service)).input.snapshot().error).toBeUndefined();
});

it('keeps a text in the box that the server never takes, and goes on with the next one', async () => {
  const longest = 'ä'.repeat(128 * 1024);
  const service = sharedService();
  let page = await openPage(service);
  await page.write(`${longest}.`);
  expect(page.box().content).toBe(`${longest}.`);
  expect(page.messages()).toEqual([]);
  expect(page.input.snapshot().error).toBe('This message is longer than 256 KB. Shorten it.');
  expect(posts(service)).toEqual([]);
  // The page takes files from this person.
  page.input.update({ visible: true, mayWrite: true, mayAttach: true }, page.access);
  await page.write(`${longest}.`);
  expect(page.input.snapshot().error).toBe(
    'This message is longer than 256 KB. Shorten it, or attach it as a file.',
  );

  await page.write('Short');
  expect(page.input.snapshot().error).toBeUndefined();
  expect(page.lines()).toEqual(['Short: Sent']);
  page.input.close();
  page = await openPage(service);
  service.answers.push({ admitted: false, heard: 'connection lost' });
  await page.write(longest);
  page.input.close();
  page = await openPage(service);
  await page.write('Short again');
  expect(page.lines()[1]).toMatch(/^ä+: Awaiting confirmation: /);
  expect(page.lines()[2]).toBe('Short again: Sent');
  expect(posts(service).map(({ body }) => body!.input)).toEqual(['Short', longest, 'Short again']);
});

it('says so if the tab cannot save a press on "Try again"', async () => {
  const service = sharedService();
  const page = await openPage(service);
  service.answers.push({ admitted: false, heard: 'connection lost' });
  await page.write('Hello');
  const before = page.lines();
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new Error('QuotaExceededError');
  });
  await page.act('asked');
  vi.restoreAllMocks();
  expect(page.lines()).toEqual(before);
  // The first copy may have arrived, so it does not say that the message was not sent.
  expect(page.input.snapshot().error).toBe(
    'Nothing was sent again, because this browser can’t save it. Your message may already have arrived.',
  );
  await page.act('asked');
  expect(page.input.snapshot().error).toBeUndefined();
  expect(page.lines()).toEqual(['Hello: Sent']);
  expect(posts(service)).toHaveLength(2);
});

it('sends nothing if the account may not write any more, and says so', async () => {
  const service = sharedService();
  const page = await openPage(service);
  page.access.requireAccess.mockRejectedValue(
    new Error('Current access does not permit this action.'),
  );
  await page.write('Hello');
  expect(posts(service)).toEqual([]);
  expect(page.box().content).toBe('Hello');
  expect(page.lines()).toEqual(['Hello: Not sent: Current access does not permit this action.']);
});

it('asks and keeps nothing for another account that signed in with this browser', async () => {
  const service = sharedService();
  const page = await openPage(service);
  service.answers.push({ admitted: false, heard: 'connection lost' });
  await page.write('Hello');
  expect(page.lines()).toHaveLength(1);
  const records = () => Object.keys({ ...sessionStorage }).filter((key) => /:messages:/.test(key));
  expect(records()).toHaveLength(1);
  const before = service.requests.length;
  page.input.setContent('Not sent yet');
  service.state.viewer = 'bob';
  await page.act('asked');
  expect(JSON.stringify(service.requests.slice(before))).not.toContain('Hello');
  expect(page.lines()).toEqual([]);
  expect(page.box()).toEqual({ content: '', attachments: [] });
  expect(page.input.snapshot().error).toBe(
    'Your sign-in changed. Open the Agent again to continue.',
  );
  expect(page.access.onAccessDoubt).toHaveBeenCalled();
  // As in every version, the tab forgets everything about the account before.
  expect(records()).toEqual([]);

  const taken = await page.write('Mine');
  expect(taken).not.toHaveBeenCalled();
  expect(page.input.snapshot().error).toBe(
    'Your sign-in changed. Open the Agent again to continue.',
  );
  expect(posts(service)).toHaveLength(1);
});

it('does not bring a message back after a sign-out', async () => {
  const service = sharedService();
  const page = await openPage(service);
  let answer!: (response: Response) => void;
  service.answers.push({
    admitted: false,
    heard: new Promise((resolve) => {
      answer = resolve;
    }),
  });
  await page.write('Hello');
  clearAgentTransport(sessionStorage);
  answer(refusal(422, 'invalid_response_input'));
  await settle();
  expect(JSON.stringify({ ...sessionStorage })).not.toContain('Hello');
});

it('ignores a late answer after the page has closed', async () => {
  const service = sharedService();
  const page = await openPage(service);
  let answer!: (response: Response) => void;
  service.answers.push({
    admitted: false,
    heard: new Promise((resolve) => {
      answer = resolve;
    }),
  });
  await page.write('Hello');
  page.input.close();
  const next = await openPage(service);
  await next.act('asked');
  expect(next.lines()).toEqual(['Hello: Sent']);
  answer(refusal(422, 'invalid_response_input'));
  await settle();
  expect((await openPage(service)).lines()).toEqual(['Hello: Sent']);
});

it('asks after the time at which a waiting message expires, and not before', async () => {
  const service = sharedService();
  service.state.queueDeadline = new Date(STARTED_AT + 60_000).toISOString();
  const page = await openPage(service);
  await page.write('Hello');
  const reads = () =>
    service.requests.filter(({ request }) => request.includes('/commands/')).length;
  const before = reads();
  service.expire(service.admitted[0]!);
  await settle(59_000);
  expect(reads()).toBe(before);
  expect(page.lines()).toEqual(['Hello: Sent']);
  await settle(10_000);
  expect(page.lines()).toEqual(['Hello: Expired before starting']);
  await settle(600_000);
  expect(reads()).toBe(before + 1);
});

it('says that a run was lost, although the server writes that only later', async () => {
  const service = sharedService();
  const page = await openPage(service);
  await page.write('Hello');
  const [message] = service.admitted;
  service.start(message!);
  await page.show(String(message!.turn));
  await settle(600_000);
  const reads = () =>
    service.requests.filter(({ request }) => request.includes('/commands/')).length;
  const whileRunning = reads();
  // The turn is over, but the status still says that it is running.
  await page.show();
  expect(reads()).toBe(whileRunning + 1);
  service.lose(message!);
  await settle(10_000);
  expect(page.lines()).toEqual([
    'Hello: We can’t tell what the Agent did with this message. Check the conversation before you send it again.',
  ]);
  await settle(600_000);
  expect(reads()).toBe(whileRunning + 2);
  page.input.close();
  expect((await openPage(service)).lines()).toHaveLength(1);
});

it('says that a status cannot be read, and asks again by itself and after a press', async () => {
  const service = sharedService();
  const page = await openPage(service);
  service.state.status = async () => refusal(503, 'response_unavailable');
  await page.write('Hello');
  const unread = 'Hello: Message status could not be confirmed. Refresh status.: ';
  expect(page.lines()).toEqual([expect.stringContaining(unread)]);
  const reads = () =>
    service.requests.filter(({ request }) => request.includes('/commands/')).length;
  const before = reads();
  await settle(10_000);
  expect(reads()).toBe(before + 1);
  await page.act('status');
  expect(reads()).toBe(before + 2);

  service.expire(service.admitted[0]!);
  service.state.status = undefined;
  await page.act('status');
  expect(page.lines()).toEqual(['Hello: Expired before starting']);
  expect(posts(service)).toHaveLength(1);
});

it('sends without waiting for the account check of a background read', async () => {
  const service = sharedService();
  const page = await openPage(service);
  // The check that every other read of this tab shares gets no answer.
  service.state.accountChecks.push(() => new Promise(() => {}));
  void page.web.agentTransport!.open('agt_2').catch(() => undefined);
  await settle();
  await page.write('Hello');
  expect(service.received()).toEqual(['Hello (queued)']);
});

it('lets only a press raise a doubt about the access, but another account always', async () => {
  const service = sharedService();
  const page = await openPage(service);
  service.answers.push({ admitted: false, heard: 'connection lost' });
  for (const code of ['response_unavailable', 'response_unavailable'])
    service.state.lookups.push(() => Promise.resolve(refusal(503, code)));
  service.state.status = async () => refusal(503, 'response_unavailable');
  await page.write('Hello');
  await page.write('Second');
  page.access.onAccessDoubt.mockClear();
  // The access can still be right, and the page would go away with the text in its box.
  page.input.setContent('Another thought');
  await settle(600_000);
  expect(page.access.onAccessDoubt).not.toHaveBeenCalled();
  await page.act('status', 1);
  expect(page.access.onAccessDoubt).toHaveBeenCalledOnce();
  expect(page.box().content).toBe('Another thought');

  page.access.onAccessDoubt.mockClear();
  service.state.viewer = 'bob';
  await settle(120_000);
  expect(page.access.onAccessDoubt).toHaveBeenCalled();
  expect(page.lines()).toEqual([]);
});

it('leaves a message to the person if the server does not know it any more', async () => {
  const service = sharedService();
  const page = await openPage(service);
  service.state.status = async () => refusal(404, 'response_not_found');
  // The same answer comes if this person may not read the Agent, and then nothing is over.
  const transcript = vi.spyOn(page.web, 'readAgentTranscript');
  transcript.mockRejectedValue(new ApiError(404, 'Not found', 'agent_not_found'));
  await page.write('Hello');
  expect(page.lines()).toEqual(['Hello: Sent']);

  transcript.mockRestore();
  await settle(10_000);
  expect(page.lines()).toEqual([
    'Hello: We can’t tell what the Agent did with this message. Check the conversation before you send it again.',
  ]);
  await page.act('returned');
  expect(page.box().content).toBe('Hello');
  await settle(600_000);
  expect(posts(service)).toHaveLength(1);
});

it('says that the owner removed a waiting message', async () => {
  const service = sharedService();
  const page = await openPage(service);
  await page.write('Hello');
  service.admitted[0]!.state = 'cancelled';
  const other = service.admitElsewhere('Something else');
  service.start(other);
  service.finish(other);
  await page.show();
  expect(page.lines()).toEqual(['Hello: Cancelled before it started']);
});

it('uses the older route in a tab without the newer protocol, with one key for each press', async () => {
  const service = sharedService('v1');
  const page = await openPage(service);
  await page.write('Hello');
  expect(page.lines()).toEqual([]);
  await page.write('Hello');
  service.answers.push({ admitted: true, heard: 'connection lost' });
  await page.write('Third');
  expect(page.lines()[0]).toMatch(/^Third: Awaiting confirmation/);
  await page.act('asked');
  expect(page.lines()).toEqual([]);
  expect(service.received()).toEqual(['Hello (queued)', 'Hello (queued)', 'Third (queued)']);
  expect(new Set(posts(service).map(({ request }) => request))).toEqual(
    new Set(['POST /api/v1/agents/agt_1/input']),
  );
});

describe('a lost answer on the older route', () => {
  const HOUR = 60 * 60 * 1000;
  /** Then somebody else writes, and this person signs in again. */
  async function lostAnswer() {
    const service = sharedService('v1');
    const page = await openPage(service);
    service.answers.push({ admitted: true, heard: 'connection lost' });
    await page.write('Hello');
    page.input.close();
    const other = service.admitElsewhere('Something else');
    service.start(other);
    service.finish(other);
    service.signInAgain();
    changeSignIn();
    return service;
  }

  it('is asked for with the same key while the server keeps it', async () => {
    const service = await lostAnswer();
    await settle(22 * HOUR);
    const page = await openPage(service);
    await page.act('asked');
    expect(page.lines()).toEqual([]);
    const [first, second] = posts(service);
    expect(second).toMatchObject({ key: first!.key, body: first!.body });
    expect(service.admitted.filter(({ text }) => text === 'Hello')).toHaveLength(1);
  });

  it('leaves the decision to the person once the key protects no longer', async () => {
    const service = await lostAnswer();
    await settle(25 * HOUR);
    const page = await openPage(service);
    await page.act('asked');
    expect(posts(service)).toHaveLength(1);
    expect(page.lines()[0]).toMatch(
      /^Hello: Not confirmed: .* Check the conversation before you send it again\. “Dismiss”/,
    );
    await page.act('returned');
    expect(page.box().content).toBe('Hello');
    expect(posts(service)).toHaveLength(1);
  });
});
