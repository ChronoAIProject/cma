import type { CmaWebClient } from '../../api/client';
import { defineRead } from '../read/spec';

const timeoutMs = 15_000;
/** The server can change a consumer at any time while its page is open. */
const live = { freshFor: 10_000, every: () => 5_000 };

function bots({ botViews }: CmaWebClient) {
  if (!botViews) throw new Error('This client cannot read consumers.');
  return botViews.bots;
}

export const botList = defineRead({
  name: 'bot.list',
  partOf: 'Every account has its own list.',
  read: (client, { after }: { readonly after?: string }, signal) =>
    bots(client).list({ after, limit: 50, timeoutMs, signal }),
  without: (page, isRefused) => ({
    ...page,
    items: page.items.filter(({ bot_id }) => !isRefused({ bot: bot_id })),
  }),
  ...live,
});

export const botDetail = defineRead({
  name: 'bot.detail',
  read: (client, id: string, signal) => bots(client).get(id, { timeoutMs, signal }),
  about: (id) => ({ bot: id }),
  ...live,
});

export const botConnections = defineRead({
  name: 'bot.connections',
  partOf: 'A connection exists before any consumer uses it.',
  read: (client, _input: null, signal) => bots(client).connections({ timeoutMs, signal }),
  without: 'No read is about a single connection.',
  ...live,
  // A refresh by the user has to end with the first answer. Polling asks again anyway.
  retry: false,
});
