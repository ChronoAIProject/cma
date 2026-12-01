import { expect, it } from 'vitest';
import { teamChannel } from '../../build/fixtures/eventGateway';
import { channelNodes, currentSelection, producerLayoutChanged } from './channelTopology';

const first = { source_id: 'source-a', type: 'telegram', bot_id: 'bot-a' };
const second = { source_id: 'source-b', type: 'telegram', bot_id: 'bot-b' };
const withSources = (...sources: unknown[]) => ({
  ...teamChannel,
  definition: { ...teamChannel.definition, sources },
});

it('follows a source after reorder and discards a selection after same-slot reconnection', () => {
  const saved = withSources(first, second);
  const original = channelNodes(saved).producers[0]?.selection;
  if (!original) throw new Error('Expected a fixture producer');
  const reordered = withSources(second, first);
  expect(currentSelection(reordered, original)).toMatchObject({ kind: 'producer', index: 1 });
  expect(producerLayoutChanged(saved, reordered)).toBe(true);
  const reconnected = withSources({ ...first, bot_id: 'new-bot' }, second);
  expect(currentSelection(reconnected, original)).toEqual({ kind: 'channel' });
  expect(producerLayoutChanged(saved, reconnected)).toBe(true);
  expect(
    producerLayoutChanged(saved, withSources({ ...first, admission: { type: 'all' } }, second)),
  ).toBe(false);
});
