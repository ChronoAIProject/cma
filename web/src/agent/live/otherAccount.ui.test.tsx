import { act, fireEvent, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { retainVerifiedTabOwner } from '../../auth/tabRecovery';
import { connectionClient } from '../../connections/client';
import { AGENT_DETAIL } from '../../test/agent';
import { mockConnectedAccount } from '../../test/connectedAccounts';
import { tabCleanup } from '../../tabCleanup';
import { resetAsyncStatusAnnouncements } from '../../ui/asyncStatus.fixture';
import { saveAgentDraft } from '../draftStorage';
import { refusal, VIEWER } from './inputService.fixture';
import { openStage, type Stage } from './inputSituations.fixture';

const OTHER = 'somebody-else';
const PRIVATE = 'Words of the first person';
const ENDED = 'Your sign-in changed. Open the Agent again to continue.';

let stage: Stage;
beforeEach(() => {
  sessionStorage.clear();
  retainVerifiedTabOwner(VIEWER, tabCleanup);
});
afterEach(() => {
  stage.close();
  resetAsyncStatusAnnouncements();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

/**
 * Everything that somebody in front of this page could read, also with a screen reader, and the
 * title of the browser tab.
 */
const readable = () =>
  [
    document.title,
    document.body.textContent,
    ...[...document.querySelectorAll('textarea, input')].map(
      (field) => (field as HTMLInputElement).value,
    ),
  ].join('\n');
const inTheTab = () => JSON.stringify({ ...sessionStorage });

/** Each place of the page that keeps a text of the person, and how the text comes there. */
const places: Record<string, () => Promise<void>> = {
  'the message box': async () => {
    stage = await openStage();
    await stage.type(PRIVATE);
  },
  'the files of the message box': async () => {
    const description = { name: `${PRIVATE}.txt`, size: 12, mediaType: 'text/plain' };
    stage = await openStage({
      before: () =>
        saveAgentDraft(VIEWER, 'agt_1', {
          revision: 'one',
          content: '',
          attachments: [{ key: 'file-1', description, status: 'reselect' }],
        }),
    });
  },
  'a message on its way': async () => {
    stage = await openStage();
    stage.service.answers.push({ admitted: false, heard: 'nothing' });
    await stage.send(PRIVATE);
  },
  'a message without an answer': async () => {
    stage = await openStage();
    stage.service.answers.push({ admitted: false, heard: 'connection lost' });
    await stage.send(PRIVATE);
  },
  'the list of what waits': async () => {
    stage = await openStage();
    await stage.send('First');
    await stage.start(0);
    await stage.send(PRIVATE);
    await stage.wait(3000);
  },
  'an open edit': async () => {
    stage = await openStage();
    await stage.send('First');
    await stage.start(0);
    await stage.send('Second');
    await stage.wait(3000);
    await stage.press('Edit queued message content');
    const row = screen.getByRole('article', { name: 'Queued message 1' });
    await act(async () =>
      fireEvent.change(within(row).getByRole('textbox'), { target: { value: PRIVATE } }),
    );
  },
  'an edit that came too late': async () => {
    stage = await openStage();
    const { service } = stage;
    await stage.send('First');
    await stage.start(0);
    await stage.send('Second');
    await stage.wait(3000);
    service.state.changes.push({
      admitted: false,
      heard: Promise.resolve(refusal(409, 'queued_input_conflict')),
    });
    await stage.editQueued(1, PRIVATE);
  },
  'the conversation': async () => {
    stage = await openStage();
    await stage.send(PRIVATE);
    await stage.start(0);
    await stage.finish(0);
  },
};

/** Both checks that can learn of another account. Each runs again when the person returns. */
const checks: Record<string, () => void> = {
  'the connections': () => void mockConnectedAccount(OTHER),
  'the transport': () => {
    stage.service.state.viewer = OTHER;
  },
};
async function comeBack() {
  await stage.setAccess('rechecking');
  await stage.setAccess('granted');
}

const rows = Object.keys(places).flatMap((place) =>
  Object.keys(checks).map((check) => ({ place, check })),
);

it.each(rows)('leaves no text in $place when $check name another account', async (row) => {
  await places[row.place]!();
  expect(readable()).toContain(PRIVATE);
  expect(document.title).toContain(AGENT_DETAIL.title);
  checks[row.check]!();
  await comeBack();
  expect(readable()).not.toContain(PRIVATE);
  expect(document.title).not.toContain(AGENT_DETAIL.title);
  expect(screen.getAllByText(ENDED)).toHaveLength(1);
  expect(screen.queryByRole('textbox')).toBeNull();
  // The other person signs in here.
  retainVerifiedTabOwner(OTHER, tabCleanup);
  expect(inTheTab()).not.toContain(PRIVATE);
});

it('has everything again for the same person after a check of the connections', async () => {
  await places['the message box']!();
  checks['the connections']!();
  await comeBack();
  expect(readable()).not.toContain(PRIVATE);
  mockConnectedAccount(VIEWER);
  retainVerifiedTabOwner(VIEWER, tabCleanup);
  await stage.reload();
  expect(stage.screen()).toMatchObject({ box: PRIVATE, saved: PRIVATE });
});

it('forgets the draft with the records of the tab when the transport has found the other account', async () => {
  await places['the message box']!();
  checks['the transport']!();
  await comeBack();
  expect(inTheTab()).not.toContain(PRIVATE);
  stage.service.state.viewer = VIEWER;
  await stage.reload();
  expect(stage.screen()).toMatchObject({ box: '', saved: '' });
});

it('opens again without a trace when the connections name the right account again', async () => {
  await places['the message box']!();
  checks['the connections']!();
  await comeBack();
  mockConnectedAccount(VIEWER);
  await stage.press(/try again|retry/i);
  expect(screen.queryByText(ENDED)).toBeNull();
  expect(stage.screen()).toMatchObject({ box: PRIVATE, editable: true, send: 'Send message' });
});

const answer = { ready: true, checked_at: '2026-09-11T00:00:00Z', services: [] };
/** Only an answer that names another account ends the page. These say nothing about the account. */
it.each<[string, () => Promise<never>]>([
  ['fails', () => Promise.reject(new Error('The connections could not be verified.'))],
  ['has no answer', () => new Promise(() => {})],
  ['names no account', () => Promise.resolve(answer as never)],
  ['names an empty account', () => Promise.resolve({ ...answer, owner: '' } as never)],
])('keeps the page when the check of the connections %s', async (_, check) => {
  await places['the message box']!();
  vi.mocked(connectionClient.check).mockImplementation(check);
  await comeBack();
  await stage.wait(60_000);
  expect(screen.queryByText(ENDED)).toBeNull();
  expect(document.title).toContain(AGENT_DETAIL.title);
  expect(stage.screen()).toMatchObject({ box: PRIVATE, saved: PRIVATE });
});

it('never shows a list that was read for the other account while the page opens', async () => {
  const waits = 'Waits for the other person';
  const asked = ({ requests }: Stage['service']) =>
    requests.some(({ request }) => request.endsWith('/queued-inputs'));
  stage = await openStage({
    before: (service) => {
      const first = service.admitElsewhere(PRIVATE);
      service.start(first);
      service.finish(first);
      service.admitElsewhere(waits);
      // The account changes right after the check for the text, and the first question is out.
      Object.defineProperty(service.state, 'viewer', {
        get: () => (asked(service) ? OTHER : VIEWER),
      });
    },
  });
  for (let step = 0; step < 40; step += 1) {
    await stage.settle(5);
    expect(readable()).not.toContain(waits);
  }
  expect(asked(stage.service)).toBe(true);
  expect(screen.getAllByText(ENDED)).toHaveLength(1);
  expect(readable()).not.toContain(PRIVATE);
});

it('ends the page also if only the reading of the list learns of the other account', async () => {
  await places['the list of what waits']!();
  const { requests, state } = stage.service;
  let count = requests.length;
  while (requests.length === count) await stage.wait(1000);
  // Nothing else is due while the page is quiet.
  expect(requests[count]!.request).toMatch(/\/queued-inputs$/);
  count = requests.length;
  state.viewer = OTHER;
  await stage.wait(10_000);
  expect(requests).toHaveLength(count);
  expect(screen.getAllByText(ENDED)).toHaveLength(1);
  expect(readable()).not.toContain(PRIVATE);
});
