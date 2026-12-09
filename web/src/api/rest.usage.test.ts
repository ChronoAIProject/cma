// @vitest-environment node
import { expect, it } from 'vitest';
import { restTransport } from '../test/rest';
import { createRestWebClient } from './rest';

it.each([0, 7, null, undefined])(
  'preserves optional cache observations from agent usage (%s)',
  async (cached) => {
    const test = restTransport();
    const client = createRestWebClient(test.sdk);
    test.reply({
      agent_id: 'agent-1',
      through_seq: 1,
      input_tokens: 10,
      cached_input_tokens: cached,
      output_tokens: 20,
      context_used: 30,
      current_turn: {
        turn_sequence: 1,
        input_tokens: 9,
        cached_input_tokens: cached,
        output_tokens: 17,
      },
    });
    await expect(client.readAgentUsage('agent-1')).resolves.toMatchObject({
      inputTokens: 10,
      cachedInputTokens: cached ?? undefined,
      outputTokens: 20,
      currentTurn: {
        inputTokens: 9,
        cachedInputTokens: cached ?? undefined,
        outputTokens: 17,
      },
    });
  },
);
