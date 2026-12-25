import { screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { AGENT_DETAIL } from '../../test/agent';
import { json } from '../transport/controller.fixture';
import { commandStatus } from '../transport/controls.fixture';
import { refuse, type ReadService } from './readService.fixture';
import { openStage, type Stage, type StageOptions } from './readSituations.fixture';

// Some rows go through minutes of simulated time, from timer to timer.
vi.setConfig({ testTimeout: 30_000 });
beforeEach(() => sessionStorage.clear());
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const oneTurn = (service: ReadService) => service.turn('agt_1', 'First question', 'First answer');
const running = (service: ReadService) => {
  oneTurn(service);
  service.startTurn('agt_1', 'Second question');
};
/** A conversation of two finished turns that takes five pages. The first turn used a tool. */
const longHistory = (service: ReadService) => {
  service.state.pageSize = 2;
  service.startTurn('agt_1', 'First question');
  const tool = { call_id: 'call_1', title: 'Run the tests' };
  service.add('agt_1', { type: 'tool_started', ...tool, kind: 'execute', status: 'in_progress' });
  service.add('agt_1', { type: 'tool_updated', ...tool, status: 'completed' });
  service.finishTurn('agt_1', 'First answer');
  service.turn('agt_1', 'Second question', 'Second answer');
};
const longRunning = (service: ReadService) => {
  longHistory(service);
  service.startTurn('agt_1', 'Third question');
};
const busyHistory = (service: ReadService) => {
  oneTurn(service);
  service.next('events', refuse(429, 'rate_limited', 20));
};
/** The answer about the head is there before the first page of the history. */
const firstPageLater = (service: ReadService) =>
  service.next('events', async () => {
    await new Promise((resolve) => setTimeout(resolve, 5));
    return json(service.log('agt_1').page(service.state.pageSize));
  });
const lost = (times: number) => Array.from({ length: times }, () => 'lost' as const);

/** Opens a conversation and waits until it is complete. */
async function opened(options: StageOptions = {}): Promise<Stage> {
  const stage = await openStage({ before: oneTurn, ...options });
  await stage.during(500);
  return stage;
}

describe('opening, new protocol', () => {
  it('O1: opens in a tab without a saved choice', async () => {
    const stage = await openStage({ before: oneTurn });
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   shows | notice: checking",
        "10 ms: access + permissions",
        "10 ms:   no longer | notice: checking",
        "10 ms:   shows | notice: Agent access: loading",
        "20 ms: account",
        "20 ms:   no longer | notice: Agent access: loading",
        "30 ms: protocol + agent + workspace + transcript + usage",
        "40 ms: account",
        "50 ms: events + head + account",
        "60 ms: account",
        "60 ms:   shows | title: Agent 1 | status: Loading activity | person: First question | agent: First answer | notice: Loading conversation activity. (quiet)",
        "70 ms: account",
        "70 ms:   no longer | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "70 ms:   shows | status: Ready",
        "80 ms: account + stream after 4",
        "90 ms: queue + account",
        "100 ms: account",
      ]
    `);
    expect(await stage.canSend()).toBe(true);
    stage.close();
  });

  it('O2: opens in a tab with a saved choice', async () => {
    const stage = await opened();
    await stage.reload();
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: cancelled: stream after 4 + account",
        "0 ms:   no longer | title: Agent 1 | status: Ready | person: First question | agent: First answer",
        "0 ms:   shows | notice: checking",
        "10 ms: access + permissions",
        "10 ms:   no longer | notice: checking",
        "10 ms:   shows | notice: Agent access: loading",
        "20 ms: account",
        "20 ms:   no longer | notice: Agent access: loading",
        "30 ms: agent + workspace + transcript + usage + events + head",
        "40 ms: account",
        "50 ms: account",
        "60 ms: account",
        "60 ms:   shows | title: Agent 1 | status: Ready | person: First question | agent: First answer",
        "70 ms: account + stream after 4",
        "80 ms: queue + account",
        "90 ms: account",
      ]
    `);
    stage.close();
  });

  // One account check admits the stream and the next page of the history.
  it('O3: loads several pages', async () => {
    const stage = await openStage({ before: longHistory });
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   shows | notice: checking",
        "10 ms: access + permissions",
        "10 ms:   no longer | notice: checking",
        "10 ms:   shows | notice: Agent access: loading",
        "20 ms: account",
        "20 ms:   no longer | notice: Agent access: loading",
        "30 ms: protocol + agent + workspace + transcript + usage",
        "40 ms: account",
        "50 ms: events + head + account",
        "60 ms: account",
        "60 ms:   shows | title: Agent 1 | status: Loading activity | person: First question | agent: First answer | person: Second question | agent: Second answer | notice: Loading conversation activity. (quiet)",
        "70 ms: account",
        "80 ms: account + stream after 10 + events after 2",
        "90 ms: queue + account",
        "100 ms: account",
        "110 ms: events after 4",
        "120 ms: account",
        "130 ms: events after 6",
        "140 ms: account",
        "150 ms: events after 8",
        "160 ms: account",
        "170 ms:   no longer | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "170 ms:   shows | status: Ready",
      ]
    `);
    stage.close();
  });

  // In a browser the short answer about the head is there first. The order of O3 stays.
  it('O12: reads the next page beside the stream if the head was faster', async () => {
    const stage = await openStage({
      before: (service) => {
        longHistory(service);
        firstPageLater(service);
      },
    });
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   shows | notice: checking",
        "10 ms: access + permissions",
        "10 ms:   no longer | notice: checking",
        "10 ms:   shows | notice: Agent access: loading",
        "20 ms: account",
        "20 ms:   no longer | notice: Agent access: loading",
        "30 ms: protocol + agent + workspace + transcript + usage",
        "40 ms: account",
        "50 ms: events + head + account",
        "60 ms: account",
        "60 ms:   shows | title: Agent 1 | status: Loading activity | person: First question | agent: First answer | person: Second question | agent: Second answer | notice: Loading conversation activity. (quiet)",
        "70 ms: account",
        "80 ms: account + stream after 10 + events after 2",
        "90 ms: queue + account",
        "100 ms: account",
        "110 ms: events after 4",
        "120 ms: account",
        "130 ms: events after 6",
        "140 ms: account",
        "150 ms: events after 8",
        "160 ms: account",
        "170 ms:   no longer | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "170 ms:   shows | status: Ready",
      ]
    `);
    stage.close();
  });

  // The head was read right before a question arrived, the first page right after it. The stream
  // starts at the head, so it brings the start of the turn once more and then its end.
  it('O13: ends an answer whose start the head did not know', async () => {
    let usage!: ReturnType<ReadService['hold']>;
    const stage = await openStage({
      before: (service) => {
        oneTurn(service);
        service.next('head', json(service.log('agt_1').head()));
        service.startTurn('agt_1', 'Second question');
        firstPageLater(service);
        usage = service.hold('usage');
      },
    });
    const { service } = stage;
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   shows | notice: checking",
        "10 ms: access + permissions",
        "10 ms:   no longer | notice: checking",
        "10 ms:   shows | notice: Agent access: loading",
        "20 ms: account",
        "20 ms:   no longer | notice: Agent access: loading",
        "30 ms: protocol + agent + workspace + transcript + usage",
        "40 ms: account",
        "50 ms: events + head + account",
        "60 ms: account",
        "60 ms:   shows | title: Agent 1 | status: Loading activity | person: First question | agent: First answer | person: Second question | notice: Loading conversation activity. (quiet) | notice: Checking response controls… | stop: not possible",
        "70 ms: account",
        "70 ms:   no longer | person: Second question | notice: Checking response controls… | stop: not possible",
        "80 ms: account + stream after 4",
        "90 ms: account + queue",
        "90 ms:   shows | person: Second question | stop: possible",
        "100 ms: account",
        "110 ms: account",
        "120 ms: account",
        "130 ms: account",
        "140 ms: queue",
        "150 ms: account",
      ]
    `);
    await stage.does(() => service.finishTurn('agt_1', 'Second answer'));
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   no longer | stop: possible",
        "0 ms:   shows | agent: Second answer",
        "10 ms: queue + account",
        "20 ms: account",
      ]
    `);
    usage(json(service.log('agt_1').usage()));
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "10 ms: account",
        "20 ms:   no longer | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "20 ms:   shows | status: Ready",
      ]
    `);
    stage.close();
  });

  it('O4: starts the stream at the head while history loads', async () => {
    const stage = await openStage({
      before: (service) => {
        longHistory(service);
        service.startTurn('agt_1', 'Third question');
      },
    });
    const { service } = stage;
    const page = service.hold('events');
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   shows | notice: checking",
        "10 ms: access + permissions",
        "10 ms:   no longer | notice: checking",
        "10 ms:   shows | notice: Agent access: loading",
        "20 ms: account",
        "20 ms:   no longer | notice: Agent access: loading",
        "30 ms: protocol + agent + workspace + transcript + usage",
        "40 ms: account",
        "50 ms: events + head + account",
        "60 ms: account",
        "60 ms:   shows | title: Agent 1 | status: Loading activity | person: First question | agent: First answer | person: Second question | agent: Second answer | person: Third question | notice: Loading conversation activity. (quiet) | notice: Checking response controls… | stop: not possible",
        "70 ms: account",
        "70 ms:   no longer | notice: Checking response controls… | stop: not possible",
        "70 ms:   shows | stop: possible",
        "80 ms: account + stream after 12",
        "90 ms: queue + account",
        "100 ms: account",
      ]
    `);
    // Nobody knows how this answer began, so its text waits until it is recorded.
    await stage.does(() => service.fragment('agt_1', 'The third answer goes on'));
    expect(await stage.during(500)).toMatchInlineSnapshot(`[]`);
    await stage.does(() => {
      service.finishTurn('agt_1', 'The third answer');
      service.startTurn('agt_1', 'Fourth question');
      service.fragment('agt_1', 'The fourth answer begins');
    });
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   shows | agent: The third answer | person: Fourth question | agent: The fourth answer begins",
        "10 ms: account",
      ]
    `);
    page(json(service.log('agt_1').page(2, 0, 12)));
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "10 ms: account",
        "20 ms: events after 2",
        "30 ms: account",
        "40 ms: events after 4",
        "50 ms: account",
        "60 ms: events after 6",
        "70 ms: account",
        "80 ms: events after 8",
        "90 ms: account",
        "100 ms: events after 10",
        "110 ms: account",
        "120 ms:   no longer | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "120 ms:   shows | status: Working | notice: Responding",
      ]
    `);
    stage.close();
  });

  it('O5: reads the first page again if the transcript is newer', async () => {
    const stage = await openStage({
      before: (service) => {
        oneTurn(service);
        const before = json(service.log('agt_1').page(200));
        service.turn('agt_1', 'Second question', 'Second answer');
        service.next('events', before);
      },
    });
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   shows | notice: checking",
        "10 ms: access + permissions",
        "10 ms:   no longer | notice: checking",
        "10 ms:   shows | notice: Agent access: loading",
        "20 ms: account",
        "20 ms:   no longer | notice: Agent access: loading",
        "30 ms: protocol + agent + workspace + transcript + usage",
        "40 ms: account",
        "50 ms: events + head + account",
        "60 ms: account",
        "60 ms:   shows | title: Agent 1 | status: Loading activity | person: First question | agent: First answer | person: Second question | agent: Second answer | notice: Loading conversation activity. (quiet)",
        "70 ms: account",
        "80 ms: account + stream after 8 + events",
        "90 ms: queue + account",
        "100 ms: account",
        "110 ms:   no longer | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "110 ms:   shows | status: Ready",
      ]
    `);
    stage.close();
  });

  it('O6: uses what pointing at the Agent has already read', async () => {
    const stage = await opened();
    stage.service.turn('agt_2', 'Another question', 'Another answer');
    await stage.point('agt_2');
    expect(await stage.during(200)).toMatchInlineSnapshot(`
      [
        "0 ms: access (agt_2)",
        "10 ms: account",
        "20 ms: protocol + agent (agt_2) + workspace + transcript (agt_2) + usage (agt_2)",
        "30 ms: account",
        "40 ms: events (agt_2) + head (agt_2)",
      ]
    `);
    await stage.open('agt_2');
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: cancelled: stream after 4 + access (agt_2) + permissions",
        "0 ms:   no longer | title: Agent 1 | status: Ready | person: First question | agent: First answer",
        "0 ms:   shows | notice: Agent access: loading",
        "10 ms: account",
        "10 ms:   no longer | notice: Agent access: loading",
        "20 ms: account",
        "30 ms: account",
        "30 ms:   shows | title: Agent 2 | status: Ready | person: Another question | agent: Another answer",
        "40 ms: account + stream after 4 (agt_2)",
        "50 ms: queue (agt_2) + account",
        "60 ms: account",
      ]
    `);
    stage.close();
  });

  it('O7: repairs history after a later page failed', async () => {
    const stage = await openStage({
      before: (service) => {
        longHistory(service);
        const page = service.log('agt_1').page(2);
        service.next('events', json(page), refuse(503, 'agent_read_unavailable'));
      },
    });
    expect(await stage.during(1000)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   shows | notice: checking",
        "10 ms: access + permissions",
        "10 ms:   no longer | notice: checking",
        "10 ms:   shows | notice: Agent access: loading",
        "20 ms: account",
        "20 ms:   no longer | notice: Agent access: loading",
        "30 ms: protocol + agent + workspace + transcript + usage",
        "40 ms: account",
        "50 ms: events + head + account",
        "60 ms: account",
        "60 ms:   shows | title: Agent 1 | status: Loading activity | person: First question | agent: First answer | person: Second question | agent: Second answer | notice: Loading conversation activity. (quiet)",
        "70 ms: account",
        "80 ms: account + stream after 10 + events after 2",
        "90 ms: queue + account",
        "100 ms: account",
        "110 ms:   no longer | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "110 ms:   shows | status: Status unavailable | notice: Earlier activity could not be loaded. Retrying…",
      ]
    `);
    expect(await stage.canSend()).toBe(true);
    stage.service.next('events', ...Array.from({ length: 3 }, () => refuse(503, 'unavailable')));
    expect(await stage.during(80_000)).toMatchInlineSnapshot(`
      [
        "4110 ms: account",
        "4120 ms: agent + workspace + transcript + usage + events",
        "14130 ms: account",
        "14140 ms: agent + workspace + transcript + usage + events",
        "29010 ms: account",
        "29020 ms: permissions",
        "34150 ms: account",
        "34160 ms: agent + workspace + transcript + usage + events",
        "59020 ms: account",
        "59030 ms: permissions",
        "64170 ms: account",
        "64180 ms: agent + workspace + transcript + usage + events",
        "64190 ms: account",
        "64200 ms: events after 2",
        "64210 ms: account",
        "64220 ms: events after 4",
        "64230 ms: account",
        "64240 ms: events after 6",
        "64250 ms: account",
        "64260 ms: events after 8",
        "64270 ms: account",
        "64280 ms:   no longer | status: Status unavailable | notice: Earlier activity could not be loaded. Retrying…",
        "64280 ms:   shows | status: Ready",
      ]
    `);
    stage.close();
  });

  it('O8: loads the history alone if the head fails', async () => {
    const stage = await openStage({
      before: (service) => {
        running(service);
        service.state.pageSize = 2;
        service.next('head', refuse(503, 'agent_read_unavailable'));
      },
    });
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   shows | notice: checking",
        "10 ms: access + permissions",
        "10 ms:   no longer | notice: checking",
        "10 ms:   shows | notice: Agent access: loading",
        "20 ms: account",
        "20 ms:   no longer | notice: Agent access: loading",
        "30 ms: protocol + agent + workspace + transcript + usage",
        "40 ms: account",
        "50 ms: events + head + account",
        "60 ms: account",
        "60 ms:   shows | title: Agent 1 | status: Loading activity | person: First question | agent: First answer | person: Second question | notice: Loading conversation activity. (quiet) | notice: Checking response controls… | stop: not possible",
        "70 ms: events after 2",
        "80 ms: account",
        "90 ms: events after 4",
        "100 ms: account",
        "110 ms: account",
        "110 ms:   no longer | status: Loading activity | notice: Loading conversation activity. (quiet) | notice: Checking response controls… | stop: not possible",
        "110 ms:   shows | status: Working | notice: Working | stop: possible",
        "120 ms: account + stream after 6",
        "130 ms: queue + account",
        "140 ms: account",
      ]
    `);
    stage.close();
  });

  it('O9: waits as long as the server named before it opens again', async () => {
    const stage = await openStage({
      before: (service) => {
        oneTurn(service);
        service.next('agent', refuse(429, 'rate_limited', 20));
      },
    });
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   shows | notice: checking",
        "10 ms: access + permissions",
        "10 ms:   no longer | notice: checking",
        "10 ms:   shows | notice: Agent access: loading",
        "20 ms: account",
        "20 ms:   no longer | notice: Agent access: loading",
        "30 ms: protocol + agent + workspace + transcript + usage",
        "40 ms: account",
        "50 ms: events + head + cancelled: events + cancelled: head",
        "50 ms:   shows | notice: Opening Agent | notice: Busy, retrying in some seconds…",
      ]
    `);
    await stage.press('Load again');
    expect(await stage.during(500)).toMatchInlineSnapshot(`[]`);
    await stage.open('home');
    await stage.open('agt_1');
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: access + permissions",
      ]
    `);
    expect(await stage.during(30_000)).toMatchInlineSnapshot(`
      [
        "18550 ms: account",
        "18560 ms: agent + workspace + transcript + usage + events + head",
        "18570 ms: account",
        "18580 ms: account",
        "18580 ms:   no longer | notice: Opening Agent | notice: Busy, retrying in some seconds…",
        "18580 ms:   shows | title: Agent 1 | status: Loading activity | person: First question | agent: First answer | notice: Loading conversation activity. (quiet)",
        "18590 ms: account",
        "18590 ms:   no longer | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "18590 ms:   shows | status: Ready",
        "18600 ms: account + stream after 4",
        "18610 ms: queue + account",
        "18620 ms: account",
        "28510 ms: account",
        "29510 ms: permissions",
      ]
    `);
    stage.close();
  });

  it('O9: repairs the history at the time that the server named', async () => {
    const stage = await openStage({ before: busyHistory });
    expect(await stage.during(30_000)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   shows | notice: checking",
        "10 ms: access + permissions",
        "10 ms:   no longer | notice: checking",
        "10 ms:   shows | notice: Agent access: loading",
        "20 ms: account",
        "20 ms:   no longer | notice: Agent access: loading",
        "30 ms: protocol + agent + workspace + transcript + usage",
        "40 ms: account",
        "50 ms: events + head + account",
        "60 ms: account",
        "60 ms:   shows | title: Agent 1 | status: Loading activity | person: First question | agent: First answer | notice: Loading conversation activity. (quiet)",
        "70 ms: account",
        "80 ms: account + stream after 4",
        "90 ms: queue + account",
        "90 ms:   no longer | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "90 ms:   shows | status: Status unavailable | notice: Earlier activity could not be loaded. Retrying…",
        "100 ms: account",
        "20090 ms: account",
        "20100 ms: agent + workspace + transcript + usage + events",
        "20110 ms: account",
        "20120 ms:   no longer | status: Status unavailable | notice: Earlier activity could not be loaded. Retrying…",
        "20120 ms:   shows | status: Ready",
      ]
    `);
    stage.close();
  });

  it('O9: waits for that time also on request', async () => {
    const stage = await openStage({ before: busyHistory });
    await stage.during(500);
    await stage.press('Load again');
    expect(await stage.during(500)).toMatchInlineSnapshot(`[]`);
    stage.close();
  });

  it('O11: opens again after the server has failed', async () => {
    const stage = await openStage({
      before: (service) => {
        oneTurn(service);
        service.next('agent', refuse(503, 'unavailable'));
      },
    });
    expect(await stage.during(5000)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   shows | notice: checking",
        "10 ms: access + permissions",
        "10 ms:   no longer | notice: checking",
        "10 ms:   shows | notice: Agent access: loading",
        "20 ms: account",
        "20 ms:   no longer | notice: Agent access: loading",
        "30 ms: protocol + agent + workspace + transcript + usage",
        "40 ms: account",
        "50 ms: events + head + cancelled: events + cancelled: head",
        "50 ms:   shows | notice: Opening Agent | notice: Busy, retrying in some seconds…",
        "1050 ms: account",
        "1060 ms: agent + workspace + transcript + usage + events + head",
        "1070 ms: account",
        "1080 ms: account",
        "1080 ms:   no longer | notice: Opening Agent | notice: Busy, retrying in some seconds…",
        "1080 ms:   shows | title: Agent 1 | status: Loading activity | person: First question | agent: First answer | notice: Loading conversation activity. (quiet)",
        "1090 ms: account",
        "1090 ms:   no longer | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "1090 ms:   shows | status: Ready",
        "1100 ms: account + stream after 4",
        "1110 ms: queue + account",
        "1120 ms: account",
      ]
    `);
    stage.close();
  });

  it('O10: ends if the conversation is another one on the next page', async () => {
    const stage = await openStage({ before: longHistory });
    const log = stage.service.log('agt_1');
    stage.service.next('events', json(log.page(2)), () => {
      log.incarnation = 'b'.repeat(64);
      return json(log.page(2, 2, 10));
    });
    expect(await stage.during(5000)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   shows | notice: checking",
        "10 ms: access + permissions",
        "10 ms:   no longer | notice: checking",
        "10 ms:   shows | notice: Agent access: loading",
        "20 ms: account",
        "20 ms:   no longer | notice: Agent access: loading",
        "30 ms: protocol + agent + workspace + transcript + usage",
        "40 ms: account",
        "50 ms: events + head + account",
        "60 ms: account",
        "60 ms:   shows | title: Agent 1 | status: Loading activity | person: First question | agent: First answer | person: Second question | agent: Second answer | notice: Loading conversation activity. (quiet)",
        "70 ms: account",
        "80 ms: account + stream after 10 + events after 2",
        "90 ms: queue + account + cancelled: stream after 10 + cancelled: account + cancelled: queue",
        "90 ms:   no longer | title: Agent 1 | status: Loading activity | person: First question | agent: First answer | person: Second question | agent: Second answer | notice: Loading conversation activity. (quiet)",
        "90 ms:   shows | notice: Agent unavailable",
      ]
    `);
    stage.close();
  });

  it('O10: ends if the approval rules change between two pages', async () => {
    const stage = await openStage({ before: longHistory });
    const log = stage.service.log('agt_1');
    const page = (from: number, action: string) => {
      const response = json(log.page(2, from));
      response.headers.set('Preference-Applied', 'cma-external-approval-v1');
      response.headers.set('CMA-Approval-Review-Origin', 'https://review.test');
      response.headers.set('CMA-External-Approval-Action', action);
      return response;
    };
    stage.service.next('head', refuse(503, 'agent_read_unavailable'));
    stage.service.next('events', page(0, 'review'), page(2, 'none'));
    expect(await stage.during(5000)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   shows | notice: checking",
        "10 ms: access + permissions",
        "10 ms:   no longer | notice: checking",
        "10 ms:   shows | notice: Agent access: loading",
        "20 ms: account",
        "20 ms:   no longer | notice: Agent access: loading",
        "30 ms: protocol + agent + workspace + transcript + usage",
        "40 ms: account",
        "50 ms: events + head + account",
        "60 ms: account",
        "60 ms:   shows | title: Agent 1 | status: Loading activity | person: First question | agent: First answer | person: Second question | agent: Second answer | notice: Loading conversation activity. (quiet)",
        "70 ms: events after 2",
        "80 ms: account",
        "90 ms:   no longer | title: Agent 1 | status: Loading activity | person: First question | agent: First answer | person: Second question | agent: Second answer | notice: Loading conversation activity. (quiet)",
        "90 ms:   shows | notice: Agent unavailableApproval access changed. Reload this Agent to refresh its approval status. Your original request is retained.",
      ]
    `);
    stage.close();
  });
});

describe('opening, older protocol', () => {
  it('L1, L2: opens page by page and streams from the transcript', async () => {
    const stage = await openStage({ protocol: 'v1', before: longHistory });
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   shows | notice: checking",
        "10 ms: access + permissions",
        "10 ms:   no longer | notice: checking",
        "10 ms:   shows | notice: Agent access: loading",
        "20 ms: account",
        "20 ms:   no longer | notice: Agent access: loading",
        "30 ms: protocol + agent + workspace + transcript + usage",
        "40 ms: account",
        "50 ms: account",
        "60 ms: account",
        "70 ms: agent + workspace + transcript + usage",
        "80 ms: old stream after 10 + old events after 0",
        "80 ms:   shows | title: Agent 1 | status: Loading activity | person: First question | agent: First answer | person: Second question | agent: Second answer | notice: Loading conversation activity. (quiet)",
        "90 ms: old events after 2",
        "100 ms: old events after 4",
        "110 ms: old events after 6",
        "120 ms: old events after 8",
        "130 ms:   no longer | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "130 ms:   shows | status: Ready",
      ]
    `);
    stage.close();
  });

  it('L3: ends if a page does not advance', async () => {
    const stage = await openStage({
      protocol: 'v1',
      before: (service) => {
        longHistory(service);
        service.next('old events', json(service.log('agt_1').oldPage(2, 0)), () =>
          json({ items: [], next: 2 }),
        );
      },
    });
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   shows | notice: checking",
        "10 ms: access + permissions",
        "10 ms:   no longer | notice: checking",
        "10 ms:   shows | notice: Agent access: loading",
        "20 ms: account",
        "20 ms:   no longer | notice: Agent access: loading",
        "30 ms: protocol + agent + workspace + transcript + usage",
        "40 ms: account",
        "50 ms: account",
        "60 ms: account",
        "70 ms: agent + workspace + transcript + usage",
        "80 ms: old stream after 10 + old events after 0",
        "80 ms:   shows | title: Agent 1 | status: Loading activity | person: First question | agent: First answer | person: Second question | agent: Second answer | notice: Loading conversation activity. (quiet)",
        "90 ms: old events after 2",
        "100 ms: cancelled: old stream after 10",
        "100 ms:   no longer | title: Agent 1 | status: Loading activity | person: First question | agent: First answer | person: Second question | agent: Second answer | notice: Loading conversation activity. (quiet)",
        "100 ms:   shows | notice: Agent unavailable",
      ]
    `);
    stage.close();
  });

  it('L4: ends the stream while a message is sent', async () => {
    const stage = await opened({ protocol: 'v1' });
    await stage.type('Second question');
    await stage.send();
    expect(await stage.during(1500)).toMatchInlineSnapshot(`
      [
        "0 ms: cancelled: old stream after 4 + old send",
        "0 ms:   shows | person: Second question",
        "10 ms: old stream after 8",
        "10 ms:   shows | agent: Answer to Second question",
      ]
    `);
    stage.close();
  });

  it('L5: keeps the conversation while it is loaded again after a Stop', async () => {
    const stage = await opened({ protocol: 'v1', before: running });
    await stage.press('Stop response');
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: old stop",
        "0 ms:   no longer | status: Working | notice: Working | stop: possible",
        "0 ms:   shows | status: Stopping | notice: Stopping… | stop: not possible",
        "10 ms: refresh the sidebar + cancelled: old stream after 6 + account",
        "10 ms:   shows | notice: Loading conversation activity. (quiet)",
        "20 ms: agent + workspace + transcript + usage",
        "30 ms: old stream after 6 + old events after 0",
        "40 ms:   no longer | notice: Loading conversation activity. (quiet)",
      ]
    `);
    await stage.does(() =>
      stage.service.add('agt_1', { type: 'turn_cancelled', turn_sequence: 5 }),
    );
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms:   no longer | status: Stopping | notice: Stopping… | stop: not possible",
        "0 ms:   shows | status: Ready",
      ]
    `);
    stage.close();
  });
});

describe('return and change of Agent', () => {
  it('A1: shows a complete conversation at once and streams from its place', async () => {
    const stage = await opened();
    await stage.open('agt_2');
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: cancelled: stream after 4 + access (agt_2) + permissions",
        "0 ms:   no longer | title: Agent 1 | status: Ready | person: First question | agent: First answer",
        "0 ms:   shows | notice: Agent access: loading",
        "10 ms: account",
        "10 ms:   no longer | notice: Agent access: loading",
        "20 ms: protocol + agent (agt_2) + workspace + transcript (agt_2) + usage (agt_2)",
        "30 ms: account",
        "40 ms: events (agt_2) + head (agt_2) + account",
        "50 ms: account",
        "50 ms:   shows | title: Agent 2 | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "60 ms: account",
        "60 ms:   no longer | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "60 ms:   shows | status: Ready",
        "70 ms: account + stream after 0 (agt_2)",
        "80 ms: queue (agt_2) + account",
        "90 ms: account",
      ]
    `);
    stage.service.turn('agt_1', 'Second question', 'Second answer');
    await stage.open('agt_1');
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: cancelled: stream after 0 (agt_2) + access + permissions",
        "0 ms:   no longer | title: Agent 2 | status: Ready",
        "0 ms:   shows | title: Agent 1 | status: Status unavailable | person: First question | agent: First answer | notice: Checking Agent access. Your conversation and draft are retained; actions are unavailable until access is verified.",
        "10 ms: account",
        "10 ms:   no longer | status: Status unavailable | notice: Checking Agent access. Your conversation and draft are retained; actions are unavailable until access is verified.",
        "10 ms:   shows | status: Ready",
        "20 ms: account + agent + workspace + stream after 4",
        "30 ms: queue + account",
        "30 ms:   shows | person: Second question | agent: Second answer",
        "40 ms: account",
      ]
    `);
    stage.close();
  });

  // The pointer reaches the link a moment before it is pressed.
  it('A8: ends what was prepared for a conversation that is complete', async () => {
    const stage = await opened();
    await stage.open('home');
    await stage.during(500);
    await stage.point('agt_1');
    expect(await stage.during(2)).toMatchInlineSnapshot(`
      [
        "0 ms: access",
      ]
    `);
    await stage.open('agt_1');
    await stage.point('agt_1', false);
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: access + permissions",
        "0 ms:   shows | title: Agent 1 | status: Ready | person: First question | agent: First answer | notice: Loading Agent settings…",
        "8 ms: account",
        "10 ms:   no longer | notice: Loading Agent settings…",
        "18 ms: account",
        "28 ms: agent + workspace + queue + stream after 4 + account",
        "38 ms: account",
        "48 ms: account",
      ]
    `);
    stage.close();
  });

  it('A9: reads a conversation once if it was left while its history was loading', async () => {
    const stage = await openStage({ before: longHistory });
    await stage.during(105);
    await stage.open('home');
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: cancelled: stream after 10 + cancelled: account",
        "0 ms:   no longer | title: Agent 1 | status: Loading activity | person: First question | agent: First answer | person: Second question | agent: Second answer | notice: Loading conversation activity. (quiet)",
      ]
    `);
    await stage.point('agt_1');
    expect(await stage.during(2)).toMatchInlineSnapshot(`
      [
        "0 ms: access",
      ]
    `);
    await stage.open('agt_1');
    await stage.point('agt_1', false);
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: access + permissions",
        "0 ms:   shows | title: Agent 1 | status: Loading activity | person: First question | agent: First answer | person: Second question | agent: Second answer | notice: Loading conversation activity. (quiet) | notice: Loading Agent settings…",
        "8 ms: account",
        "10 ms:   no longer | notice: Loading Agent settings…",
        "18 ms: account + agent + workspace + transcript + usage + events + head",
        "28 ms: queue + account",
        "38 ms: account",
        "48 ms: account",
        "58 ms: account",
        "68 ms: account + stream after 10 + events after 2",
        "78 ms: queue + account",
        "88 ms: account + events after 4",
        "98 ms: account",
        "108 ms: events after 6",
        "118 ms: account",
        "128 ms: events after 8",
        "138 ms: account",
        "148 ms:   no longer | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "148 ms:   shows | status: Ready",
      ]
    `);
    stage.close();
  });

  it('A2: repairs an incomplete history after its waiting time', async () => {
    const stage = await openStage({
      before: (service) => {
        longHistory(service);
        const page = service.log('agt_1').page(2);
        service.next('events', json(page), refuse(503, 'agent_read_unavailable'));
      },
    });
    await stage.during(500);
    await stage.open('agt_2');
    await stage.during(500);
    await stage.open('agt_1');
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: cancelled: stream after 0 (agt_2) + access + permissions",
        "0 ms:   no longer | title: Agent 2 | status: Ready",
        "0 ms:   shows | title: Agent 1 | status: Status unavailable | person: First question | agent: First answer | person: Second question | agent: Second answer | notice: Earlier activity could not be loaded. Retrying… | notice: Checking Agent access. Your conversation and draft are retained; actions are unavailable until access is verified.",
        "10 ms: account",
        "10 ms:   no longer | notice: Checking Agent access. Your conversation and draft are retained; actions are unavailable until access is verified.",
        "20 ms: account + stream after 10",
        "30 ms: queue + account",
        "40 ms: account",
      ]
    `);
    expect(await stage.during(10_000)).toMatchInlineSnapshot(`
      [
        "3610 ms: account",
        "3620 ms: agent + workspace + transcript + usage + events",
        "3630 ms: account",
        "3640 ms: events after 2",
        "3650 ms: account",
        "3660 ms: events after 4",
        "3670 ms: account",
        "3680 ms: events after 6",
        "3690 ms: account",
        "3700 ms: events after 8",
        "3710 ms: account",
        "3720 ms:   no longer | status: Status unavailable | notice: Earlier activity could not be loaded. Retrying…",
        "3720 ms:   shows | status: Ready",
      ]
    `);
    stage.close();
  });

  it('A3: drops late answers of the Agent before', async () => {
    const stage = await openStage({ before: oneTurn });
    const transcript = stage.service.hold('transcript');
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   shows | notice: checking",
        "10 ms: access + permissions",
        "10 ms:   no longer | notice: checking",
        "10 ms:   shows | notice: Agent access: loading",
        "20 ms: account",
        "20 ms:   no longer | notice: Agent access: loading",
        "30 ms: protocol + agent + workspace + transcript + usage",
        "40 ms: account",
        "50 ms: events + head + account",
        "60 ms: account",
        "60 ms:   shows | title: Agent 1 | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "70 ms: account",
        "80 ms: account + stream after 4",
        "90 ms: queue + account",
        "100 ms: account",
      ]
    `);
    stage.service.turn('agt_2', 'Another question', 'Another answer');
    await stage.open('agt_2');
    transcript(json(stage.service.log('agt_1').transcript()));
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: cancelled: transcript + cancelled: stream after 4 + access (agt_2) + permissions",
        "0 ms:   no longer | title: Agent 1 | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "0 ms:   shows | notice: Agent access: loading",
        "10 ms: account",
        "10 ms:   no longer | notice: Agent access: loading",
        "20 ms: protocol + agent (agt_2) + workspace + transcript (agt_2) + usage (agt_2)",
        "30 ms: account",
        "40 ms: events (agt_2) + head (agt_2) + account",
        "50 ms: account",
        "50 ms:   shows | title: Agent 2 | status: Loading activity | person: Another question | agent: Another answer | notice: Loading conversation activity. (quiet)",
        "60 ms: account",
        "60 ms:   no longer | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "60 ms:   shows | status: Ready",
        "70 ms: account + stream after 4 (agt_2)",
        "80 ms: queue (agt_2) + account",
        "90 ms: account",
      ]
    `);
    stage.close();
  });

  it('A4: keeps the conversation while it is loaded again on request', async () => {
    const stage = await opened();
    await stage.press('Load again');
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: cancelled: stream after 4 + account",
        "0 ms:   no longer | status: Ready",
        "0 ms:   shows | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "10 ms: agent + workspace + transcript + usage + events + head",
        "20 ms: account",
        "30 ms: account",
        "40 ms: account",
        "40 ms:   no longer | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "40 ms:   shows | status: Ready",
        "50 ms: account + stream after 4",
        "60 ms: queue",
        "70 ms: account",
      ]
    `);
    stage.close();
  });
});

describe('a conversation that is loaded again', () => {
  it('A5: shows a long one part by part and goes on with its running answer', async () => {
    const stage = await opened({ before: longRunning });
    const { service } = stage;
    const history = service.hold('events');
    await stage.press('Load again');
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: cancelled: stream after 12 + account",
        "0 ms:   no longer | status: Working | notice: Working",
        "0 ms:   shows | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "10 ms: agent + workspace + transcript + usage + events + head",
        "20 ms: account",
        "30 ms: account",
        "30 ms:   no longer | stop: possible",
        "30 ms:   shows | notice: Checking response controls… | stop: not possible",
        "40 ms: account",
        "40 ms:   no longer | notice: Checking response controls… | stop: not possible",
        "40 ms:   shows | stop: possible",
        "50 ms: account + stream after 12",
        "60 ms: queue + account",
        "70 ms: account",
      ]
    `);
    await stage.does(() => service.finishTurn('agt_1', 'Third answer'));
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   no longer | stop: possible",
        "0 ms:   shows | agent: Third answer",
        "10 ms: queue + account",
        "20 ms: account",
      ]
    `);
    history(json(service.log('agt_1').page(2)));
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "10 ms: account",
        "20 ms: events after 2",
        "30 ms: account",
        "40 ms: events after 4",
        "50 ms: account",
        "60 ms: events after 6",
        "70 ms: account",
        "80 ms: events after 8",
        "90 ms: account",
        "100 ms: events after 10",
        "110 ms: account",
        "120 ms: events after 12",
        "130 ms: account",
        "140 ms:   no longer | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "140 ms:   shows | status: Ready",
      ]
    `);
    stage.close();
  });

  it('A5: keeps the old text while only the position of the new one is there', async () => {
    const stage = await opened({ before: longRunning });
    const { service } = stage;
    const text = service.hold('transcript');
    const history = service.hold('events');
    await stage.press('Load again');
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: cancelled: stream after 12 + account",
        "0 ms:   no longer | status: Working | notice: Working",
        "0 ms:   shows | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "10 ms: agent + workspace + transcript + usage + events + head",
        "20 ms: account",
        "30 ms: account",
      ]
    `);
    await stage.does(() => service.finishTurn('agt_1', 'Third answer'));
    text(json(service.log('agt_1').transcript()));
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "10 ms: account",
        "20 ms: account",
        "30 ms: account + stream after 12",
        "40 ms: queue + account",
        "40 ms:   no longer | stop: possible",
        "40 ms:   shows | agent: Third answer",
        "50 ms: account",
        "60 ms: account",
        "70 ms: account",
        "80 ms: queue",
        "90 ms: account",
      ]
    `);
    history(json(service.log('agt_1').page(2)));
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "10 ms: account",
        "20 ms: events after 2",
        "30 ms: account",
        "40 ms: events after 4",
        "50 ms: account",
        "60 ms: events after 6",
        "70 ms: account",
        "80 ms: events after 8",
        "90 ms: account",
        "100 ms: events after 10",
        "110 ms: account",
        "120 ms: events after 12",
        "130 ms: account",
        "140 ms:   no longer | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "140 ms:   shows | status: Ready",
      ]
    `);
    stage.close();
  });

  it('A7: keeps the text and its stream if nothing of the new one could be read', async () => {
    const stage = await opened({ before: running });
    const { service } = stage;
    service.next('transcript', refuse(503, 'unavailable'));
    service.next('events', refuse(503, 'unavailable'));
    await stage.press('Load again');
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: cancelled: stream after 6 + account",
        "0 ms:   no longer | status: Working | notice: Working",
        "0 ms:   shows | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "10 ms: agent + workspace + transcript + usage + events + head",
        "20 ms: account",
        "30 ms: account",
        "40 ms: account",
        "50 ms: account",
        "50 ms:   no longer | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "50 ms:   shows | status: Status unavailable | notice: Earlier activity could not be loaded. Retrying…",
        "60 ms: stream after 6",
      ]
    `);
    await stage.does(() => service.finishTurn('agt_1', 'Second answer'));
    expect(await stage.during(10_000)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   no longer | stop: possible",
        "0 ms:   shows | agent: Second answer",
        "10 ms: queue + account",
        "20 ms: account",
        "4550 ms: account",
        "4560 ms: agent + workspace + transcript + usage + events",
        "4570 ms: account",
        "4580 ms: account",
        "4580 ms:   no longer | status: Status unavailable | notice: Earlier activity could not be loaded. Retrying…",
        "4580 ms:   shows | status: Ready",
        "4590 ms: queue",
        "4600 ms: account",
      ]
    `);
    stage.close();
  });

  const stopped = (service: ReadService) => {
    longHistory(service);
    service.state.details.agt_1 = { status: 'stopped', restart_available: true };
  };

  it('A6: shows that a restarted Agent runs while its history cannot be read', async () => {
    const stage = await opened({ before: stopped });
    const { service } = stage;
    service.state.details.agt_1 = { status: 'ready' };
    service.next('agent', refuse(503, 'unavailable'), refuse(503, 'unavailable'));
    service.next('events', ...Array.from({ length: 5 }, () => refuse(503, 'unavailable')));
    await stage.press('Restart Agent');
    expect(await stage.during(30_000)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   no longer | restart: possible",
        "0 ms:   shows | restart: not possible",
        "10 ms: restart",
        "20 ms: account",
        "30 ms: refresh the sidebar + cancelled: stream after 10 + account",
        "30 ms:   shows | notice: Loading conversation activity. (quiet)",
        "40 ms: agent + workspace + transcript + usage + events + head",
        "50 ms: cancelled: workspace + cancelled: transcript + cancelled: usage + cancelled: events + cancelled: head + account",
        "50 ms:   no longer | notice: Loading conversation activity. (quiet)",
        "50 ms:   shows | notice: Earlier activity could not be loaded. Retrying…",
        "60 ms: stream after 10",
        "1050 ms: account",
        "1060 ms: account + agent + workspace",
        "1070 ms: agent + workspace + transcript + usage + events",
        "6070 ms: account",
        "6080 ms: agent + workspace",
        "6090 ms: account",
        "6100 ms:   no longer | status: Agent stopped | restart: not possible",
        "6100 ms:   shows | status: Status unavailable",
        "21080 ms: account",
        "21090 ms: agent + workspace + transcript + usage + events",
        "29510 ms: account",
        "29520 ms: permissions",
      ]
    `);
    expect(await stage.canSend()).toBe(true);
    stage.close();
  });

  it('A6: shows the new details of a restarted Agent before its history', async () => {
    const stage = await opened({ before: stopped });
    const { service } = stage;
    service.state.details.agt_1 = { status: 'ready' };
    const history = service.hold('events');
    await stage.press('Restart Agent');
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   no longer | restart: possible",
        "0 ms:   shows | restart: not possible",
        "10 ms: restart",
        "20 ms: account",
        "30 ms: refresh the sidebar + cancelled: stream after 10 + account",
        "30 ms:   shows | notice: Loading conversation activity. (quiet)",
        "40 ms: agent + workspace + transcript + usage + events + head",
        "50 ms: account",
        "60 ms: account",
        "60 ms:   no longer | status: Agent stopped | restart: not possible",
        "60 ms:   shows | status: Loading activity",
        "70 ms: account",
        "80 ms: account + stream after 10",
        "90 ms: queue",
        "100 ms: account",
      ]
    `);
    history(json(service.log('agt_1').page(2)));
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "10 ms: account",
        "20 ms: events after 2",
        "30 ms: account",
        "40 ms: events after 4",
        "50 ms: account",
        "60 ms: events after 6",
        "70 ms: account",
        "80 ms: events after 8",
        "90 ms: account",
        "100 ms:   no longer | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "100 ms:   shows | status: Ready",
      ]
    `);
    stage.close();
  });
});

describe('stream', () => {
  it('S1, S6: connects again from its place and reads the queue once', async () => {
    const stage = await opened();
    await stage.does(stage.service.endStreams);
    expect(await stage.during(1000)).toMatchInlineSnapshot(`
      [
        "250 ms: account",
        "260 ms: stream after 4",
        "270 ms: account",
        "280 ms: queue",
        "290 ms: account",
      ]
    `);
    stage.close();
  });

  it('S1: waits longer after each attempt that brings nothing', async () => {
    const stage = await opened();
    stage.service.next('stream', ...lost(9));
    await stage.does(stage.service.endStreams);
    expect(await stage.during(50_000)).toMatchInlineSnapshot(`
      [
        "250 ms: account",
        "260 ms: stream after 4",
        "770 ms: account",
        "780 ms: stream after 4",
        "1790 ms: account",
        "1800 ms: stream after 4",
        "2500 ms:   shows | notice: Live updates are reconnecting. Recorded activity is retained.",
        "3810 ms: account",
        "3820 ms: stream after 4",
        "7830 ms: account",
        "7840 ms: stream after 4",
        "15850 ms: account",
        "15860 ms: stream after 4",
        "23870 ms: account",
        "23880 ms: stream after 4",
        "29510 ms: account",
        "29520 ms: permissions",
        "31890 ms: account",
        "31900 ms: stream after 4",
        "39910 ms: account",
        "39920 ms: stream after 4",
        "47930 ms: account",
        "47940 ms: stream after 4",
        "47950 ms: account",
        "47950 ms:   no longer | notice: Live updates are reconnecting. Recorded activity is retained.",
        "47960 ms: queue",
        "47970 ms: account",
      ]
    `);
    stage.close();
  });

  it('S1: starts with short waits again once something arrived', async () => {
    const stage = await opened();
    stage.service.next('stream', ...lost(4));
    await stage.does(stage.service.endStreams);
    await stage.during(9000);
    await stage.does(() => stage.service.turn('agt_1', 'Second question', 'Second answer'));
    await stage.does(stage.service.endStreams);
    expect(await stage.during(1000)).toMatchInlineSnapshot(`
      [
        "0 ms:   shows | person: Second question | agent: Second answer",
        "250 ms: account",
        "260 ms: stream after 8",
        "270 ms: account",
        "280 ms: queue",
        "290 ms: account",
      ]
    `);
    stage.close();
  });

  it('S2: takes the notice back once the stream is connected', async () => {
    const stage = await opened();
    stage.service.next('stream', ...lost(5));
    await stage.does(stage.service.endStreams);
    expect(await stage.during(16_000)).toMatchInlineSnapshot(`
      [
        "250 ms: account",
        "260 ms: stream after 4",
        "770 ms: account",
        "780 ms: stream after 4",
        "1790 ms: account",
        "1800 ms: stream after 4",
        "2500 ms:   shows | notice: Live updates are reconnecting. Recorded activity is retained.",
        "3810 ms: account",
        "3820 ms: stream after 4",
        "7830 ms: account",
        "7840 ms: stream after 4",
        "15850 ms: account",
        "15860 ms: stream after 4",
        "15870 ms: account",
        "15870 ms:   no longer | notice: Live updates are reconnecting. Recorded activity is retained.",
        "15880 ms: queue",
        "15890 ms: account",
      ]
    `);
    stage.close();
  });

  it('S2: accepts and closes without a byte, five times', async () => {
    const stage = await opened();
    const empty = () =>
      new Response(new ReadableStream({ start: (body) => body.close() }), {
        headers: { 'content-type': 'text/event-stream' },
      });
    stage.service.next('stream', empty, empty, empty, empty, empty);
    await stage.does(stage.service.endStreams);
    expect(await stage.during(16_000)).toMatchInlineSnapshot(`
      [
        "250 ms: account",
        "260 ms: stream after 4",
        "270 ms: account",
        "280 ms: queue",
        "290 ms: account",
        "770 ms: account",
        "780 ms: stream after 4",
        "790 ms: account",
        "800 ms: queue",
        "810 ms: account",
        "1790 ms: account",
        "1800 ms: stream after 4",
        "1810 ms: account",
        "1820 ms: queue",
        "1830 ms: account",
        "2500 ms:   shows | notice: Live updates are reconnecting. Recorded activity is retained.",
        "3810 ms: account",
        "3820 ms: stream after 4",
        "3830 ms: account",
        "3840 ms: queue",
        "3850 ms: account",
        "7830 ms: account",
        "7840 ms: stream after 4",
        "7850 ms: account",
        "7860 ms: queue",
        "7870 ms: account",
        "15850 ms: account",
        "15860 ms: stream after 4",
        "15870 ms: account",
        "15870 ms:   no longer | notice: Live updates are reconnecting. Recorded activity is retained.",
        "15880 ms: queue",
        "15890 ms: account",
      ]
    `);
    stage.close();
  });

  it('S3: does not connect before the time the server named', async () => {
    const stage = await opened();
    stage.service.next('stream', refuse(429, 'rate_limited', 20));
    await stage.does(stage.service.endStreams);
    expect(await stage.during(25_000)).toMatchInlineSnapshot(`
      [
        "250 ms: account",
        "260 ms: stream after 4",
        "2500 ms:   shows | notice: Live updates are reconnecting. Recorded activity is retained.",
        "20270 ms: account",
        "20280 ms: stream after 4",
        "20290 ms: account",
        "20290 ms:   no longer | notice: Live updates are reconnecting. Recorded activity is retained.",
        "20300 ms: queue",
        "20310 ms: account",
      ]
    `);
    stage.close();
  });

  it('S4: takes a silent stream as lost after 45 seconds', async () => {
    const stage = await opened();
    stage.service.state.heartbeats = false;
    expect(await stage.during(50_000)).toMatchInlineSnapshot(`
      [
        "29510 ms: account",
        "29520 ms: permissions",
        "44590 ms: cancelled: stream after 4",
        "44840 ms: account",
        "44850 ms: stream after 4",
        "44860 ms: account",
        "44870 ms: queue",
        "44880 ms: account",
      ]
    `);
    stage.close();
  });

  it('S5: connects at once after an accepted Stop', async () => {
    const stage = await opened({ before: running });
    const { service } = stage;
    const empty = () =>
      new Response(new ReadableStream({ start: (body) => body.close() }), {
        headers: { 'content-type': 'text/event-stream' },
      });
    service.next('stream', ...Array.from({ length: 7 }, () => empty));
    await stage.does(service.endStreams);
    await stage.during(9000);
    await stage.press('Stop response');
    expect(await stage.during(20_000)).toMatchInlineSnapshot(`
      [
        "0 ms: account + controls",
        "0 ms:   no longer | status: Working | stop: possible",
        "0 ms:   shows | status: Stopping | notice: Stopping… | stop: not possible",
        "10 ms: account",
        "20 ms: stop",
        "30 ms: account",
        "40 ms: account + command",
        "50 ms: stream after 6 + account",
        "60 ms: account",
        "70 ms: queue",
        "80 ms: account",
        "310 ms: account + command",
        "320 ms: account",
        "1060 ms: account + command",
        "1070 ms: account",
        "3080 ms: account + command",
        "3090 ms: account",
        "6850 ms: account",
        "6860 ms: stream after 6",
        "6870 ms: account",
        "6880 ms: queue",
        "6890 ms: account",
        "7100 ms: account + command",
        "7110 ms: account",
        "14870 ms: account",
        "14880 ms: stream after 6",
        "14890 ms: account",
        "14890 ms:   no longer | notice: Live updates are reconnecting. Recorded activity is retained.",
        "14900 ms: queue",
        "14910 ms: account",
        "15120 ms: account + command",
        "15130 ms: account",
      ]
    `);
    stage.close();
  });

  it('S7: ends after a refusal that no repetition changes', async () => {
    const stage = await opened();
    stage.service.next('stream', refuse(400, 'invalid_cursor'));
    await stage.does(stage.service.endStreams);
    expect(await stage.during(20_000)).toMatchInlineSnapshot(`
      [
        "250 ms: account",
        "260 ms: stream after 4",
        "270 ms:   shows | notice: Live Agent updates are unavailable. Refused by the fixture",
      ]
    `);
    stage.close();
  });

  it('S8: older protocol, connects again without progress', async () => {
    const stage = await opened({ protocol: 'v1' });
    stage.service.next('old stream', ...lost(8));
    await stage.does(stage.service.endStreams);
    expect(await stage.during(60_000)).toMatchInlineSnapshot(`
      [
        "250 ms: old stream after 4",
        "760 ms: old stream after 4",
        "1770 ms: old stream after 4",
        "2500 ms:   shows | notice: Live updates are reconnecting. Recorded activity is retained.",
        "3780 ms: old stream after 4",
        "7790 ms: old stream after 4",
        "15800 ms: old stream after 4",
        "23810 ms: old stream after 4",
        "29510 ms: account",
        "29520 ms: permissions",
        "31820 ms: old stream after 4",
        "39830 ms: old stream after 4",
        "42340 ms:   no longer | notice: Live updates are reconnecting. Recorded activity is retained.",
        "59520 ms: account",
        "59530 ms: permissions",
      ]
    `);
    stage.close();
  });

  it('S8: older protocol, connects again once', async () => {
    const stage = await opened({ protocol: 'v1' });
    await stage.does(stage.service.endStreams);
    await stage.during(1000);
    await stage.does(() => stage.service.turn('agt_1', 'Second question', 'Second answer'));
    expect(await stage.during(1000)).toMatchInlineSnapshot(`
      [
        "0 ms:   shows | person: Second question | agent: Second answer",
      ]
    `);
    stage.close();
  });

  it('S9: ends after an event of another Agent', async () => {
    const stage = await opened();
    const { service } = stage;
    service.turn('agt_2', 'Not for this page', 'Not for this page');
    const [event] = service.log('agt_2').items;
    await stage.does(() => service.frame(service.log('agt_2').frame(event!)));
    expect(await stage.during(20_000)).toMatchInlineSnapshot(`
      [
        "0 ms: cancelled: stream after 4",
        "0 ms:   shows | notice: Live Agent updates are unavailable. The Agent operation did not complete.",
      ]
    `);
    stage.close();
  });
});

describe('hidden tab, access and account', () => {
  it('H1, H2: ends the stream while hidden and goes on from its place', async () => {
    const stage = await opened();
    await stage.hide();
    expect(await stage.during(60_000)).toMatchInlineSnapshot(`
      [
        "0 ms: cancelled: stream after 4",
      ]
    `);
    stage.service.turn('agt_1', 'Second question', 'Second answer');
    await stage.show();
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "10 ms: access + permissions",
        "20 ms: account + stream after 4",
        "30 ms: queue",
        "30 ms:   shows | person: Second question | agent: Second answer",
        "40 ms: account",
      ]
    `);
    stage.close();
  });

  it('H1, H2: the same in the older protocol', async () => {
    const stage = await opened({ protocol: 'v1' });
    await stage.hide();
    await stage.during(60_000);
    stage.service.turn('agt_1', 'Second question', 'Second answer');
    await stage.show();
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "10 ms: access + permissions",
        "20 ms: old stream after 4",
        "30 ms:   shows | person: Second question | agent: Second answer",
      ]
    `);
    stage.close();
  });

  it('H1: waits for the time that the server named, also after the return', async () => {
    const stage = await opened();
    stage.service.next('stream', refuse(429, 'rate_limited', 30));
    await stage.does(stage.service.endStreams);
    await stage.during(1000);
    await stage.hide();
    await stage.during(5000);
    await stage.show();
    expect(await stage.during(30_000)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "10 ms: access + permissions",
        "20 ms: account",
        "30 ms: queue",
        "40 ms: account",
        "2520 ms:   shows | notice: Live updates are reconnecting. Recorded activity is retained.",
        "24270 ms: account",
        "24280 ms: stream after 4",
        "24290 ms:   no longer | notice: Live updates are reconnecting. Recorded activity is retained.",
      ]
    `);
    stage.close();
  });

  it('H3: loads an incomplete history from its first page', async () => {
    const stage = await openStage({
      before: (service) => {
        longHistory(service);
        service.next('events', json(service.log('agt_1').page(2)), new Promise(() => {}));
      },
    });
    await stage.during(500);
    await stage.hide();
    expect(await stage.during(5000)).toMatchInlineSnapshot(`
      [
        "0 ms: cancelled: events after 2 + cancelled: stream after 10",
      ]
    `);
    await stage.show();
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "10 ms: access + permissions",
        "20 ms: account",
        "30 ms: agent + workspace + transcript + usage + queue + events + head",
        "40 ms: account",
        "50 ms: account + cancelled: account + account",
        "60 ms: account + stream after 10",
        "70 ms: account + events after 2",
        "80 ms: queue + account",
        "90 ms: account + events after 4",
        "100 ms: account",
        "110 ms: events after 6",
        "120 ms: account",
        "130 ms: events after 8",
        "140 ms: account",
        "150 ms:   no longer | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "150 ms:   shows | status: Ready",
      ]
    `);
    stage.close();
  });

  it('H3: goes on with a running answer before that history is there', async () => {
    const stage = await openStage({
      before: (service) => {
        longRunning(service);
        service.next('events', json(service.log('agt_1').page(2)), new Promise(() => {}));
      },
    });
    const { service } = stage;
    await stage.during(500);
    await stage.hide();
    await stage.during(5000);
    const head = service.hold('head');
    const history = service.hold('events');
    await stage.show();
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "10 ms: access + permissions",
        "20 ms: account",
        "20 ms:   no longer | stop: not possible",
        "20 ms:   shows | stop: possible",
        "30 ms: agent + workspace + transcript + usage + queue + events + head",
        "40 ms: account",
        "50 ms: account + cancelled: account",
        "50 ms:   no longer | stop: possible",
        "50 ms:   shows | notice: Checking response controls… | stop: not possible",
      ]
    `);
    const position = json(service.log('agt_1').head());
    await stage.does(() => service.finishTurn('agt_1', 'Third answer'));
    expect(await stage.during(500)).toMatchInlineSnapshot(`[]`);
    head(position);
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "10 ms: account",
        "20 ms: stream after 12 + account",
        "20 ms:   no longer | notice: Checking response controls… | stop: not possible",
        "20 ms:   shows | stop: possible",
        "30 ms: queue + account + cancelled: account + account",
        "30 ms:   no longer | stop: possible",
        "30 ms:   shows | agent: Third answer",
        "40 ms: account",
        "50 ms: account",
        "60 ms: account",
        "70 ms: queue",
        "80 ms: account",
      ]
    `);
    history(json(service.log('agt_1').page(2)));
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "10 ms: account",
        "20 ms: events after 2",
        "30 ms: account",
        "40 ms: events after 4",
        "50 ms: account",
        "60 ms: events after 6",
        "70 ms: account",
        "80 ms: events after 8",
        "90 ms: account",
        "100 ms: events after 10",
        "110 ms: account",
        "120 ms: events after 12",
        "130 ms: account",
        "140 ms:   no longer | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "140 ms:   shows | status: Ready",
      ]
    `);
    stage.close();
  });

  it('H1: shows an answer that ended while the tab was hidden', async () => {
    const stage = await opened({ before: running });
    await stage.hide();
    await stage.does(() => stage.service.finishTurn('agt_1', 'Second answer'));
    await stage.during(1000);
    await stage.show();
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "10 ms: access + permissions",
        "20 ms: account + stream after 6",
        "20 ms:   no longer | stop: not possible",
        "20 ms:   shows | stop: possible",
        "30 ms: queue + account",
        "30 ms:   no longer | status: Working | notice: Working | stop: possible",
        "30 ms:   shows | status: Ready | agent: Second answer",
        "40 ms: account",
        "50 ms: account",
        "60 ms: account",
        "70 ms: queue",
        "80 ms: account",
      ]
    `);
    stage.close();
  });

  it('H4: keeps the stream when only the window gets the focus', async () => {
    const stage = await opened();
    await stage.focusWindow();
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: permissions",
      ]
    `);
    stage.close();
  });

  it('H5: ends the stream while offline', async () => {
    const stage = await opened();
    await stage.setOnline(false);
    expect(await stage.during(5000)).toMatchInlineSnapshot(`
      [
        "0 ms: cancelled: stream after 4",
      ]
    `);
    await stage.setOnline(true);
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "10 ms: access + permissions",
        "20 ms: account + stream after 4",
        "30 ms: queue",
        "40 ms: account",
      ]
    `);
    stage.close();
  });

  it('H5: loads an incomplete history again once the page is online', async () => {
    const stage = await openStage({
      before: (service) => {
        longHistory(service);
        service.next('events', json(service.log('agt_1').page(2)), new Promise(() => {}));
      },
    });
    await stage.during(500);
    await stage.setOnline(false);
    expect(await stage.during(5000)).toMatchInlineSnapshot(`
      [
        "0 ms: cancelled: events after 2 + cancelled: stream after 10",
      ]
    `);
    await stage.setOnline(true);
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "10 ms: access + permissions",
        "20 ms: account",
        "30 ms: agent + workspace + transcript + usage + queue + events + head",
        "40 ms: account",
        "50 ms: account + cancelled: account + account",
        "60 ms: account + stream after 10",
        "70 ms: account + events after 2",
        "80 ms: queue + account",
        "90 ms: account + events after 4",
        "100 ms: account",
        "110 ms: events after 6",
        "120 ms: account",
        "130 ms: events after 8",
        "140 ms: account",
        "150 ms:   no longer | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "150 ms:   shows | status: Ready",
      ]
    `);
    stage.close();
  });

  const opening = (status: number, code: string) =>
    openStage({
      before: (service) => {
        oneTurn(service);
        service.next('agent', refuse(status, code));
      },
    });

  it('H6: ends if the Agent is not there', async () => {
    const stage = await opening(404, 'agent_not_found');
    expect(await stage.during(20_000)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   shows | notice: checking",
        "10 ms: access + permissions",
        "10 ms:   no longer | notice: checking",
        "10 ms:   shows | notice: Agent access: loading",
        "20 ms: account",
        "20 ms:   no longer | notice: Agent access: loading",
        "30 ms: protocol + agent + workspace + transcript + usage",
        "40 ms: account",
        "50 ms: events + head + cancelled: events + cancelled: head",
        "50 ms:   shows | notice: Agent unavailableThis Agent is no longer available. Return to Agents to select another.",
      ]
    `);
    stage.close();
  });

  it('H6: ends without permission', async () => {
    const stage = await opening(403, 'forbidden');
    expect(await stage.during(20_000)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   shows | notice: checking",
        "10 ms: access + permissions",
        "10 ms:   no longer | notice: checking",
        "10 ms:   shows | notice: Agent access: loading",
        "20 ms: account",
        "20 ms:   no longer | notice: Agent access: loading",
        "30 ms: protocol + agent + workspace + transcript + usage",
        "40 ms: account",
        "50 ms: events + head + cancelled: events + cancelled: head",
        "50 ms:   shows | notice: Agent unavailableYou do not have access to this Agent.",
      ]
    `);
    stage.close();
  });

  it('H6: ends without a sign-in', async () => {
    const stage = await opening(401, 'unauthenticated');
    expect(await stage.during(20_000)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   shows | notice: checking",
        "10 ms: access + permissions",
        "10 ms:   no longer | notice: checking",
        "10 ms:   shows | notice: Agent access: loading",
        "20 ms: account",
        "20 ms:   no longer | notice: Agent access: loading",
        "30 ms: protocol + agent + workspace + transcript + usage",
        "40 ms: account",
        "50 ms: events + head + cancelled: events + cancelled: head",
        "50 ms:   shows | notice: Agent unavailableYour sign-in has expired. Reload the page to sign in again.",
      ]
    `);
    stage.close();
  });

  it('H6: tries again when the person comes back to the tab', async () => {
    const stage = await opening(403, 'forbidden');
    await stage.during(1000);
    await stage.hide();
    await stage.during(1000);
    await stage.show();
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "10 ms: access + permissions",
        "20 ms: account",
        "30 ms: agent + workspace + transcript + usage + events + head",
        "40 ms: account",
        "50 ms: account",
        "50 ms:   no longer | notice: Agent unavailableYou do not have access to this Agent.",
        "50 ms:   shows | title: Agent 1 | status: Loading activity | person: First question | agent: First answer | notice: Loading conversation activity. (quiet)",
        "60 ms: account",
        "60 ms:   no longer | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "60 ms:   shows | status: Ready",
        "70 ms: account + stream after 4",
        "80 ms: queue + account",
        "90 ms: account",
      ]
    `);
    stage.close();
  });

  it('H7: loads everything after a detail refresh without permission', async () => {
    const stage = await opened();
    const refused = () => refuse(403, 'forbidden');
    stage.service.next('agent', refused, refused);
    await stage.press('Refresh the details');
    expect(await stage.during(20_000)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "10 ms: agent + workspace",
        "20 ms: cancelled: workspace + cancelled: stream after 4 + account",
        "20 ms:   no longer | title: Agent 1 | status: Ready | person: First question | agent: First answer",
        "30 ms: agent + workspace + transcript + usage + events + head",
        "40 ms: cancelled: workspace + cancelled: transcript + cancelled: usage + cancelled: events + cancelled: head",
        "40 ms:   shows | notice: Agent unavailableYou do not have access to this Agent.",
      ]
    `);
    stage.close();
  });

  it('H8: ends everything while access is checked', async () => {
    const stage = await opened({ before: running });
    await stage.hide();
    await stage.during(1000);
    const access = stage.service.hold('access');
    await stage.show();
    expect(await stage.during(3000)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "10 ms: access + permissions",
      ]
    `);
    expect(await stage.canSend()).toBe(false);
    access(refuse(403, 'forbidden'));
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "10 ms:   no longer | title: Agent 1 | status: Working | person: First question | agent: First answer | person: Second question | notice: Working | stop: not possible",
        "10 ms:   shows | notice: Agent access: error",
      ]
    `);
    stage.close();
  });

  it('H8: a retired Agent does not come back in this visit', async () => {
    const stage = await opened();
    const detail = {
      ...AGENT_DETAIL,
      worktree: { ...AGENT_DETAIL.worktree, id: 'wkt_1' },
      sandbox: { ...AGENT_DETAIL.sandbox, status: 'retired' as const },
    };
    await stage.retire({ detail, viewerId: '', authEpoch: 0 });
    expect(await stage.during(1000)).toMatchInlineSnapshot(`
      [
        "0 ms: cancelled: stream after 4 + transcript",
        "0 ms:   no longer | title: Agent 1 | status: Ready | person: First question | agent: First answer",
        "0 ms:   shows | notice: This agent's cloud computer was deleted. The conversation is kept read-only.",
        "10 ms:   shows | person: First question | agent: First answer",
      ]
    `);
    await stage.retire(undefined);
    expect(await stage.during(1000)).toMatchInlineSnapshot(`
      [
        "0 ms:   no longer | person: First question | agent: First answer | notice: This agent's cloud computer was deleted. The conversation is kept read-only.",
      ]
    `);
    stage.close();
  });

  it('H9: ends when a check of the stream names another account', async () => {
    const stage = await opened();
    const other = { id: 'bob', handle: 'Bob', visitor: false, capabilities: [] };
    stage.service.next('account', json({ status: 'authenticated', user: other }));
    await stage.does(stage.service.endStreams);
    expect(await stage.during(5000)).toMatchInlineSnapshot(`
      [
        "250 ms: account",
        "260 ms:   no longer | title: Agent 1 | status: Ready | person: First question | agent: First answer",
        "260 ms:   shows | notice: Agent unavailableYour sign-in changed. Open the Agent again to continue.",
      ]
    `);
    stage.close();
  });

  it('H9: starts anew for another account on return to the tab', async () => {
    const stage = await opened();
    await stage.hide();
    await stage.during(1000);
    const other = { id: 'bob', handle: 'Bob', visitor: false, capabilities: [] };
    stage.service.state.identity = { status: 'authenticated', user: other };
    await stage.show();
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "10 ms: access + permissions",
        "10 ms:   no longer | title: Agent 1 | status: Ready | person: First question | agent: First answer",
        "10 ms:   shows | notice: Agent access: loading",
        "20 ms: account",
        "20 ms:   no longer | notice: Agent access: loading",
        "30 ms: protocol + agent + workspace + transcript + usage",
        "40 ms: account",
        "50 ms: events + head + account",
        "60 ms: account",
        "60 ms:   shows | title: Agent 1 | status: Loading activity | person: First question | agent: First answer | notice: Loading conversation activity. (quiet) | notice: Only the owner can send messages to this agent.",
        "70 ms: account",
        "70 ms:   no longer | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "70 ms:   shows | status: Ready",
        "80 ms: account + stream after 4",
        "90 ms: queue + account",
        "100 ms: account",
      ]
    `);
    stage.close();
  });

  it('H10: goes on for the same person with other rights', async () => {
    const stage = await opened();
    await stage.hide();
    await stage.during(1000);
    const same = { id: 'alice', handle: 'Alice', visitor: false, capabilities: [] };
    stage.service.state.identity = { status: 'authenticated', user: same };
    await stage.show();
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "10 ms: access + permissions",
        "10 ms:   no longer | title: Agent 1 | status: Ready | person: First question | agent: First answer",
        "10 ms:   shows | notice: Agent access: loading",
        "20 ms: account + stream after 4",
        "20 ms:   no longer | notice: Agent access: loading",
        "20 ms:   shows | title: Agent 1 | status: Ready | person: First question | agent: First answer",
        "30 ms: account",
        "40 ms: agent + workspace + queue + account",
        "50 ms: account",
        "60 ms: account",
      ]
    `);
    stage.close();
  });
});

describe('details and preparation', () => {
  it('D1: joins several refreshes', async () => {
    const stage = await opened();
    await stage.press('Refresh the details');
    await stage.press('Refresh the details');
    await stage.press('Refresh the details');
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "10 ms: agent + workspace",
        "20 ms: account",
        "30 ms: account",
        "40 ms: agent + workspace",
        "50 ms: account",
      ]
    `);
    stage.close();
  });

  it('D2: keeps newer details when a page of history arrives', async () => {
    const stage = await openStage({ before: longHistory });
    const { service } = stage;
    const page = service.hold('events');
    await stage.during(200);
    service.state.details.agt_1 = { title: 'A new title' };
    await stage.press('Refresh the details');
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "10 ms: agent + workspace",
        "20 ms: account",
        "30 ms:   no longer | title: Agent 1",
        "30 ms:   shows | title: A new title",
      ]
    `);
    page(json(service.log('agt_1').page(2)));
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "10 ms: account",
        "20 ms: events after 2",
        "30 ms: account",
        "40 ms: events after 4",
        "50 ms: account",
        "60 ms: events after 6",
        "70 ms: account",
        "80 ms: events after 8",
        "90 ms: account",
        "100 ms:   no longer | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "100 ms:   shows | status: Ready",
      ]
    `);
    stage.close();
  });

  it('D3: tries the Workspace once more', async () => {
    const stage = await opened();
    const refused = () => refuse(503, 'unavailable');
    stage.service.next('workspace', refused, refused);
    await stage.press('Refresh the details');
    expect(await stage.during(20_000)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "10 ms: agent + workspace",
        "20 ms:   shows | notice: Workspace status is temporarily unavailable (HTTP 503). Reconnecting.",
        "5020 ms: account",
        "5030 ms: agent + workspace",
      ]
    `);
    stage.close();
  });

  it('D4: waits for the time that the server named for the details, also in a new visit', async () => {
    const stage = await opened();
    stage.service.next('agent', refuse(429, 'rate_limited', 20));
    await stage.press('Refresh the details');
    await stage.during(1000);
    await stage.open('home');
    await stage.during(1000);
    await stage.open('agt_1');
    expect(await stage.during(25_000)).toMatchInlineSnapshot(`
      [
        "0 ms: access + permissions",
        "0 ms:   shows | title: Agent 1 | status: Ready | person: First question | agent: First answer | notice: Loading Agent settings…",
        "10 ms: account",
        "10 ms:   no longer | notice: Loading Agent settings…",
        "20 ms: account + stream after 4",
        "30 ms: queue + account",
        "40 ms: account",
        "18020 ms: account",
        "18030 ms: agent + workspace",
        "18040 ms: account",
      ]
    `);
    stage.close();
  });

  it('D5: says why nothing is shown when the details are refused while a repair waits', async () => {
    const stage = await openStage({ before: busyHistory });
    await stage.during(500);
    stage.service.next('agent', refuse(403, 'forbidden'));
    await stage.press('Refresh the details');
    expect(await stage.during(25_000)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "10 ms: agent + workspace",
        "20 ms: cancelled: workspace + cancelled: stream after 4",
        "20 ms:   no longer | title: Agent 1 | status: Status unavailable | person: First question | agent: First answer | notice: Earlier activity could not be loaded. Retrying…",
        "20 ms:   shows | notice: Opening Agent | notice: Busy, retrying in some seconds…",
        "19590 ms: account",
        "19600 ms: agent + workspace + transcript + usage + events + head",
        "19610 ms: account",
        "19620 ms: account",
        "19620 ms:   no longer | notice: Opening Agent | notice: Busy, retrying in some seconds…",
        "19620 ms:   shows | title: Agent 1 | status: Loading activity | person: First question | agent: First answer | notice: Loading conversation activity. (quiet)",
        "19630 ms: account",
        "19630 ms:   no longer | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "19630 ms:   shows | status: Ready",
        "19640 ms: account + stream after 4",
        "19650 ms: queue + account",
        "19660 ms: account",
      ]
    `);
    stage.close();
  });

  const starting = {
    status: 'starting',
    ready_at: undefined,
    first_message: { state: 'queued', purpose: 'task', queued_at: '2026-09-16T00:00:00Z' },
  };
  const preparing = (service: ReadService) => {
    service.state.details.agt_1 = starting;
  };

  it('P1: asks for the details while an Agent starts', async () => {
    const stage = await openStage({ before: preparing });
    expect(await stage.during(20_000)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   shows | notice: checking",
        "10 ms: access + permissions",
        "10 ms:   no longer | notice: checking",
        "10 ms:   shows | notice: Agent access: loading",
        "20 ms: account",
        "20 ms:   no longer | notice: Agent access: loading",
        "30 ms: protocol + agent + workspace + transcript + usage",
        "40 ms: account",
        "50 ms: events + head + account",
        "60 ms: account",
        "60 ms:   shows | notice: Getting its cloud computer ready",
        "70 ms: account",
        "80 ms: account + agent + stream after 0",
        "90 ms: queue + account",
        "100 ms: account",
        "990 ms: account",
        "1000 ms: agent",
        "2810 ms: account",
        "2820 ms: agent",
        "6430 ms: account",
        "6440 ms: agent",
        "10950 ms: account",
        "10960 ms: agent",
        "15470 ms: account",
        "15480 ms: agent",
        "19990 ms: account",
        "20000 ms: agent",
      ]
    `);
    stage.close();
  });

  it('P2: loads the conversation when the details changed', async () => {
    const stage = await openStage({ before: preparing });
    await stage.during(500);
    stage.service.state.sandboxEvents = 1;
    await stage.does(() => stage.service.startTurn('agt_1', 'The first request'));
    stage.service.state.details.agt_1 = {
      status: 'working',
      first_message: { ...starting.first_message, state: 'execution_observed', turn_sequence: 1 },
    };
    expect(await stage.during(6000)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   no longer | notice: Getting its cloud computer ready",
        "0 ms:   shows | title: Agent 1 | status: Preparing | person: The first request | stop: possible",
        "10 ms: queue + account",
        "20 ms: account",
        "490 ms: account",
        "500 ms: agent",
        "510 ms: account",
        "520 ms: agent + workspace + transcript + usage + events",
        "520 ms:   no longer | status: Preparing",
        "520 ms:   shows | status: Working | notice: Working",
        "530 ms: account",
        "540 ms: sandbox events + refresh the sidebar",
        "550 ms: sandbox events",
        "2040 ms: account",
        "2050 ms: agent",
        "2960 ms: account",
        "2970 ms: agent",
        "4780 ms: account",
        "4790 ms: agent",
      ]
    `);
    await stage.does(() => stage.service.finishTurn('agt_1', 'The first answer'));
    stage.service.state.details.agt_1 = {
      status: 'ready',
      first_message: {
        ...starting.first_message,
        state: 'completed',
        completed_at: '2026-09-16T00:00:10Z',
      },
    };
    expect(await stage.during(10_000)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   no longer | notice: Working | stop: possible",
        "0 ms:   shows | agent: The first answer",
        "10 ms: queue + account",
        "20 ms: account",
        "2400 ms: account",
        "2410 ms: agent",
        "2420 ms: account",
        "2430 ms: agent + workspace + transcript + usage + events",
        "2440 ms: account",
        "2450 ms: sandbox events + refresh the sidebar",
        "2450 ms:   no longer | status: Working",
        "2450 ms:   shows | status: Ready",
      ]
    `);
    stage.close();
  });

  it('P3: asks at once when the conversation is available', async () => {
    const stage = await openStage({ before: preparing });
    await stage.during(12_000);
    await stage.does(() => stage.service.add('agt_1', { type: 'conversation_available' }));
    expect(await stage.during(3000)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "10 ms: agent",
      ]
    `);
    stage.close();
  });
});

describe('a preparation', () => {
  const starting = (service: ReadService) => {
    oneTurn(service);
    service.state.details.agt_1 = { status: 'starting', ready_at: undefined };
  };

  it('P4: takes its notice back once the server has answered again', async () => {
    const stage = await opened({ before: starting });
    stage.service.next('agent', 'lost');
    expect(await stage.during(8000)).toMatchInlineSnapshot(`
      [
        "490 ms: account",
        "500 ms: agent",
        "510 ms:   shows | notice: Preparation progress could not be refreshed. Reconnecting.",
        "5510 ms: account",
        "5520 ms: agent",
        "5530 ms:   no longer | notice: Preparation progress could not be refreshed. Reconnecting.",
        "7330 ms: account",
        "7340 ms: agent",
      ]
    `);
    stage.close();
  });

  it('P5: refreshes the sidebar at the end, also the second time', async () => {
    const stage = await opened({ before: starting });
    stage.service.state.details.agt_1 = {};
    expect(await stage.during(3000)).toMatchInlineSnapshot(`
      [
        "490 ms: account",
        "500 ms: agent",
        "510 ms: account",
        "520 ms: agent + workspace + transcript + usage + events",
        "530 ms: account",
        "540 ms: sandbox events + refresh the sidebar",
        "540 ms:   no longer | status: Preparing",
        "540 ms:   shows | status: Ready",
      ]
    `);
    stage.service.state.details.agt_1 = { status: 'starting', ready_at: undefined };
    await stage.press('Refresh the details');
    await stage.during(500);
    stage.service.state.details.agt_1 = {};
    expect(await stage.during(3000)).toMatchInlineSnapshot(`
      [
        "450 ms: account",
        "460 ms: agent",
        "470 ms: account",
        "480 ms: agent + workspace + transcript + usage + events",
        "490 ms: account",
        "500 ms: sandbox events + refresh the sidebar",
        "500 ms:   no longer | status: Preparing",
        "500 ms:   shows | status: Ready",
      ]
    `);
    stage.close();
  });
});

describe('Stop and queue', () => {
  it('T1, T2: follows an accepted Stop to its end and does not ask again on return', async () => {
    const stage = await opened({ before: running });
    await stage.press('Stop response');
    expect(await stage.during(20_000)).toMatchInlineSnapshot(`
      [
        "0 ms: account + controls",
        "0 ms:   no longer | status: Working | notice: Working | stop: possible",
        "0 ms:   shows | status: Stopping | notice: Stopping… | stop: not possible",
        "10 ms: account",
        "20 ms: stop",
        "30 ms: account",
        "40 ms: account + command",
        "50 ms: account",
        "310 ms: account + command",
        "320 ms: account",
        "1060 ms: account + command",
        "1070 ms: account",
        "3080 ms: account + command",
        "3090 ms: account",
        "7100 ms: account + command",
        "7110 ms: account",
        "9610 ms: account",
        "9620 ms: queue",
        "9630 ms: account",
        "15120 ms: account + command",
        "15130 ms: account",
        "19640 ms: account",
        "19650 ms: queue",
        "19660 ms: account",
      ]
    `);
    await stage.does(() =>
      stage.service.add('agt_1', { type: 'turn_cancelled', turn_sequence: 5 }),
    );
    expect(await stage.during(20_000)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   no longer | status: Stopping | notice: Stopping… | stop: not possible",
        "0 ms:   shows | status: Ready",
        "10 ms: queue + account",
        "20 ms: account",
        "9510 ms: account",
        "9520 ms: permissions",
      ]
    `);
    await stage.hide();
    await stage.during(1000);
    await stage.show();
    expect(await stage.during(5000)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "10 ms: access + permissions",
        "20 ms: account + stream after 7",
        "30 ms: queue",
        "40 ms: account",
      ]
    `);
    stage.close();
  });

  it('T3: looks up a saved Stop once and does not repeat it', async () => {
    const stage = await opened({ before: running });
    stage.service.hold('stop');
    await stage.press('Stop response');
    await stage.during(500);
    await stage.reload();
    expect(await stage.during(5000)).toMatchInlineSnapshot(`
      [
        "0 ms: cancelled: stream after 6 + cancelled: stop + account",
        "0 ms:   no longer | title: Agent 1 | status: Stopping | person: First question | agent: First answer | person: Second question | notice: Stopping… | stop: not possible",
        "0 ms:   shows | notice: checking",
        "10 ms: access + permissions",
        "10 ms:   no longer | notice: checking",
        "10 ms:   shows | notice: Agent access: loading",
        "20 ms: account",
        "20 ms:   no longer | notice: Agent access: loading",
        "30 ms: agent + workspace + transcript + usage + events + head",
        "40 ms: account",
        "50 ms: account",
        "60 ms: account + account",
        "60 ms:   shows | title: Agent 1 | status: Working | person: First question | agent: First answer | person: Second question | notice: Working | notice: Checking Stop request… | stop: not possible",
        "70 ms: look up the Stop + account + stream after 6",
        "80 ms: queue + account",
        "80 ms:   no longer | notice: Working | notice: Checking Stop request…",
        "80 ms:   shows | notice: The reply is still running.",
        "90 ms: account",
      ]
    `);
    stage.close();
  });

  it('T4: offers Stop for a first reply without reading its controls', async () => {
    const stage = await openStage({
      before: (service) => {
        service.startTurn('agt_1', 'The first request');
        service.state.details.agt_1 = {
          status: 'working',
          first_message: {
            state: 'execution_observed',
            purpose: 'task',
            queued_at: '2026-09-16T00:00:00Z',
            turn_sequence: 1,
          },
        };
      },
    });
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   shows | notice: checking",
        "10 ms: access + permissions",
        "10 ms:   no longer | notice: checking",
        "10 ms:   shows | notice: Agent access: loading",
        "20 ms: account",
        "20 ms:   no longer | notice: Agent access: loading",
        "30 ms: protocol + agent + workspace + transcript + usage",
        "40 ms: account",
        "50 ms: events + head + account",
        "60 ms: account",
        "60 ms:   shows | title: Agent 1 | status: Loading activity | person: The first request | notice: Loading conversation activity. (quiet) | notice: Checking response controls… | stop: not possible",
        "70 ms: account",
        "70 ms:   no longer | status: Loading activity | notice: Loading conversation activity. (quiet) | notice: Checking response controls… | stop: not possible",
        "70 ms:   shows | status: Working | notice: Working | stop: possible",
        "80 ms: account + agent + stream after 2",
        "90 ms: queue + account",
        "100 ms: account",
      ]
    `);
    await stage.press('Stop response');
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account + controls",
        "0 ms:   no longer | status: Working | notice: Working | stop: possible",
        "0 ms:   shows | status: Stopping | notice: Stopping… | stop: not possible",
        "10 ms: account",
        "20 ms: stop",
        "30 ms: account",
        "40 ms: account + command",
        "50 ms: account",
        "310 ms: account + command",
        "320 ms: account",
        "490 ms: account",
        "500 ms: agent",
      ]
    `);
    stage.close();
  });

  it('T5: waits for the time that the server named for the status, also over a hidden tab', async () => {
    const stage = await opened({ before: running });
    stage.service.next('command', refuse(429, 'rate_limited', 20));
    await stage.press('Stop response');
    expect(await stage.during(5000)).toMatchInlineSnapshot(`
      [
        "0 ms: account + controls",
        "0 ms:   no longer | status: Working | notice: Working | stop: possible",
        "0 ms:   shows | status: Stopping | notice: Stopping… | stop: not possible",
        "10 ms: account",
        "20 ms: stop",
        "30 ms: account",
        "40 ms: account + command",
      ]
    `);
    await stage.hide();
    await stage.during(5000);
    await stage.show();
    expect(await stage.during(15_000)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "10 ms: access + permissions",
        "20 ms: account + stream after 6",
        "30 ms: queue",
        "40 ms: account",
        "10050 ms: account + command",
        "10060 ms: account",
        "10070 ms: account + queue",
        "10080 ms: account",
        "11080 ms: account + command",
        "11090 ms: account",
        "13100 ms: account + command",
        "13110 ms: account",
      ]
    `);
    stage.close();
  });

  /** A page load while a Stop has no answer. The first questions about it find a busy server. */
  const unanswered = async (failures: number) => {
    const stage = await opened({ before: running });
    stage.service.hold('stop');
    await stage.press('Stop response');
    await stage.during(500);
    stage.service.next(
      'lookup',
      ...Array.from({ length: failures }, () => refuse(503, 'unavailable')),
    );
    await stage.reload();
    return stage;
  };

  it('T6: looks up a saved Stop once while the server fails, and again on request', async () => {
    const stage = await unanswered(3);
    expect(await stage.during(20_000)).toMatchInlineSnapshot(`
      [
        "0 ms: cancelled: stream after 6 + cancelled: stop + account",
        "0 ms:   no longer | title: Agent 1 | status: Stopping | person: First question | agent: First answer | person: Second question | notice: Stopping… | stop: not possible",
        "0 ms:   shows | notice: checking",
        "10 ms: access + permissions",
        "10 ms:   no longer | notice: checking",
        "10 ms:   shows | notice: Agent access: loading",
        "20 ms: account",
        "20 ms:   no longer | notice: Agent access: loading",
        "30 ms: agent + workspace + transcript + usage + events + head",
        "40 ms: account",
        "50 ms: account",
        "60 ms: account + account",
        "60 ms:   shows | title: Agent 1 | status: Working | person: First question | agent: First answer | person: Second question | notice: Working | notice: Checking Stop request… | stop: not possible",
        "70 ms: look up the Stop + account + stream after 6",
        "80 ms: queue + account",
        "80 ms:   no longer | notice: Working | notice: Checking Stop request…",
        "80 ms:   shows | notice: The reply is still running.",
        "90 ms: account",
        "10100 ms: account",
        "10110 ms: queue",
        "10120 ms: account",
      ]
    `);
    await stage.press('Try stopping again');
    expect(await stage.during(20_000)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   no longer | notice: The reply is still running.",
        "0 ms:   shows | notice: Working | notice: Checking Stop request…",
        "10 ms: look up the Stop",
        "20 ms:   no longer | notice: Working | notice: Checking Stop request…",
        "20 ms:   shows | notice: The reply is still running.",
        "130 ms: account",
        "140 ms: queue",
        "150 ms: account",
        "10010 ms: account",
        "10020 ms: permissions",
        "10160 ms: account",
        "10170 ms: queue",
        "10180 ms: account",
      ]
    `);
    stage.close();
  });

  it('T6: looks it up again after the conversation was read again, and takes no message before', async () => {
    const stage = await unanswered(1);
    await stage.during(2000);
    expect(await stage.canSend()).toBe(false);
    await stage.press('Load again');
    expect(await stage.during(2000)).toMatchInlineSnapshot(`
      [
        "0 ms: cancelled: stream after 6 + account",
        "0 ms:   no longer | status: Working | notice: The reply is still running.",
        "0 ms:   shows | status: Loading activity | notice: Loading conversation activity. (quiet) | notice: We couldn’t confirm the reply stopped.",
        "10 ms: agent + workspace + transcript + usage + events + head",
        "20 ms: account",
        "30 ms: account + account",
        "30 ms:   no longer | notice: We couldn’t confirm the reply stopped.",
        "30 ms:   shows | notice: Checking Stop request…",
        "40 ms: look up the Stop + account",
        "40 ms:   no longer | status: Loading activity | notice: Loading conversation activity. (quiet)",
        "40 ms:   shows | status: Working | notice: Working",
        "50 ms: account + stream after 6",
        "50 ms:   no longer | notice: Working | notice: Checking Stop request…",
        "50 ms:   shows | notice: The reply is still running.",
        "60 ms: queue + account",
        "70 ms: account",
      ]
    `);
    stage.close();
  });

  it('T7: reads the conversation again when a Stop takes too long', async () => {
    const stage = await opened({ before: running });
    await stage.press('Stop response');
    await stage.during(31_000);
    const history = stage.service.hold('events');
    await stage.press('Check status');
    expect(await stage.during(1000)).toMatchInlineSnapshot(`
      [
        "0 ms: cancelled: stream after 6 + account",
        "0 ms:   shows | notice: Loading conversation activity. (quiet)",
        "10 ms: agent + workspace + transcript + usage + events + head",
        "20 ms: account",
        "30 ms: account + command",
        "40 ms: account",
        "50 ms: account + stream after 6",
        "60 ms: queue + account",
        "70 ms: account",
      ]
    `);
    expect(screen.getByRole('button', { name: 'Checking…' })).toBeDisabled();
    history(json(stage.service.log('agt_1').page(200)));
    expect(await stage.during(1000)).toMatchInlineSnapshot(`
      [
        "10 ms: account",
        "20 ms:   no longer | notice: Loading conversation activity. (quiet)",
        "60 ms: account + command",
        "70 ms: account",
      ]
    `);
    expect(screen.getByRole('button', { name: 'Check status' })).toBeEnabled();
    stage.close();
  });

  it('T8: drops a status that arrives after the reply has ended', async () => {
    const stage = await opened({ before: running });
    const status = stage.service.hold('command');
    await stage.press('Stop response');
    await stage.during(500);
    await stage.does(() => stage.service.finishTurn('agt_1', 'Second answer'));
    expect(await stage.during(500)).toMatchInlineSnapshot(`
      [
        "0 ms: account",
        "0 ms:   no longer | status: Stopping | notice: Stopping… | stop: not possible",
        "0 ms:   shows | status: Ready | agent: Second answer",
        "10 ms: queue + account",
        "20 ms: account",
      ]
    `);
    status(refuse(404, 'not_found'));
    expect(await stage.during(20_000)).toMatchInlineSnapshot(`[]`);
    stage.close();
  });

  it('T9: says that a Stop failed, and asks no more', async () => {
    const stage = await opened({ before: running });
    stage.service.next('command', json({ ...commandStatus(null, 5, true), status: 'failed' }));
    await stage.press('Stop response');
    expect(await stage.during(20_000)).toMatchInlineSnapshot(`
      [
        "0 ms: account + controls",
        "0 ms:   no longer | status: Working | notice: Working | stop: possible",
        "0 ms:   shows | status: Stopping | notice: Stopping… | stop: not possible",
        "10 ms: account",
        "20 ms: stop",
        "30 ms: account",
        "40 ms: account + command",
        "50 ms: account",
        "60 ms:   no longer | status: Stopping | notice: Stopping… | stop: not possible",
        "60 ms:   shows | status: Working | notice: The Stop request could not be delivered. | stop: possible",
        "9610 ms: account",
        "9620 ms: queue",
        "9630 ms: account",
        "19640 ms: account",
        "19650 ms: queue",
        "19660 ms: account",
      ]
    `);
    stage.close();
  });

  it('Q1: does not poll while the conversation is quiet', async () => {
    const stage = await opened();
    expect(await stage.during(130_000)).toMatchInlineSnapshot(`
      [
        "29510 ms: account",
        "29520 ms: permissions",
        "59520 ms: account",
        "59530 ms: permissions",
        "89530 ms: account",
        "89540 ms: permissions",
        "119540 ms: account",
        "119550 ms: permissions",
      ]
    `);
    stage.close();
  });
});
