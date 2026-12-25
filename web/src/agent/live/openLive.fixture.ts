import type { CmaWebClient } from '../../api/client';
import { createReadRuntime } from '../../data/readRuntime';
import { LiveAgents } from './LiveAgent';
import type { Access } from './reading';

export const confirmed: Access = { epoch: 1 };

/** Opens an Agent as the page does, but without a page. */
export function openLive(client: CmaWebClient, viewer?: string) {
  const live = new LiveAgents(client, createReadRuntime(), viewer).find('agt_1');
  const close = live.start();
  live.permit(confirmed);
  const ready = () => {
    const { state } = live.snapshot();
    if (state.status !== 'ready') throw new Error(`The Agent is ${state.status}.`);
    return state;
  };
  return { live, close, ready };
}
