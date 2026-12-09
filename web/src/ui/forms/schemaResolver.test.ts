import { describe, expect, it } from 'vitest';
import type { ResolverOptions } from 'react-hook-form';
import { triggerContent } from '../../api-client/trigger-authoring/types';
import {
  ChannelCreateRequestSchema,
  ChannelUpdateRequestSchema,
} from '../../api-client/cmaeg/types/channels';
import { ProtocolError } from '../../api-client/errors';
import { validateStep } from '../../trigger-publisher/model';
import { schemaResolver } from './schemaResolver';
import { channelUpdateValues, channelValues, triggerValues } from './schemaResolver.fixture';

const options: ResolverOptions<Record<string, unknown>> = {
  fields: {},
  shouldUseNativeValidation: false,
};
const fieldError = { type: 'schema', message: 'Check this value.' };

describe('API schema resolver feasibility', () => {
  it('returns the actual normalized values for both request shapes', async () => {
    for (const [parse, values] of [
      [triggerContent, triggerValues()],
      [ChannelCreateRequestSchema, channelValues()],
      [ChannelUpdateRequestSchema, channelUpdateValues()],
    ] as const) {
      expect(
        await schemaResolver<Record<string, unknown>, Record<string, unknown>>(parse)(
          values,
          undefined,
          options,
        ),
      ).toEqual({
        values,
        errors: {},
      });
    }
  });

  it('maps nested object errors and missing fields in the Trigger wizard', async () => {
    const trigger = triggerValues();
    const { errors, values } = await schemaResolver(triggerContent)(
      { ...trigger, presentation: { ...trigger.presentation, title: undefined } },
      undefined,
      options,
    );
    expect(errors).toEqual({ presentation: { title: fieldError } });
    expect(values).toEqual({});
    const { errors: inline } = await schemaResolver(triggerContent)(
      {
        ...trigger,
        target: {
          ...trigger.target,
          inline: {
            ...trigger.target.inline,
            agent: { ...trigger.target.inline?.agent, model: 1 },
          },
        },
      },
      undefined,
      options,
    );
    expect(inline).toEqual({ target: { inline: { agent: { model: fieldError } } } });
  });

  it('maps nested object errors on Channel create and update', async () => {
    const channel = channelValues();
    const invalid = {
      ...channel,
      profile: { ...channel.profile, model: { ...channel.profile.model, model: false } },
    };
    expect(await schemaResolver(ChannelCreateRequestSchema)(invalid, undefined, options)).toEqual({
      values: {},
      errors: { profile: { model: { model: fieldError } } },
    });
    expect(
      await schemaResolver(ChannelUpdateRequestSchema)(
        { ...invalid, expected_version: 1 },
        undefined,
        options,
      ),
    ).toEqual({ values: {}, errors: { profile: { model: { model: fieldError } } } });
  });

  it('cannot distinguish which quick message has an invalid field', async () => {
    const trigger = triggerValues();
    const messages = trigger.quick_messages!;
    const first = { ...trigger, quick_messages: [{ ...messages[0], text: 7 }, messages[1]] };
    const second = { ...trigger, quick_messages: [messages[0], { ...messages[1], text: 7 }] };
    for (const input of [first, second]) {
      expect(() => triggerContent(input)).toThrow('quick_messages: text: expected a string');
      expect(await schemaResolver(triggerContent)(input, undefined, options)).toEqual({
        values: {},
        errors: { quick_messages: { root: fieldError } },
      });
    }
  });

  it('cannot distinguish which Channel source has an invalid field', async () => {
    const channel = channelValues();
    const sources = channel.sources;
    for (const index of [0, 1]) {
      const input = {
        ...channel,
        sources: sources.map((source, i) => (i === index ? { ...source, bot_id: 7 } : source)),
      };
      expect(() => ChannelCreateRequestSchema(input)).toThrow('sources: bot_id: expected a string');
      expect(await schemaResolver(ChannelCreateRequestSchema)(input, undefined, options)).toEqual({
        values: {},
        errors: { sources: { root: fieldError } },
      });
    }
  });

  it('cannot collect a later wizard step issue after a prior field fails', async () => {
    const trigger = triggerValues();
    const input = {
      ...trigger,
      presentation: { ...trigger.presentation, title: 12 },
      first_message: false,
    };
    const first = await schemaResolver(triggerContent)(input, undefined, {
      ...options,
      criteriaMode: 'all',
      names: ['first_message'],
    });
    expect(first.errors).toEqual({ presentation: { title: fieldError } });
    // A structurally valid draft can still fail the existing authoring rules.
    const blank = { ...trigger, presentation: { ...trigger.presentation, title: '' } };
    expect(triggerContent(blank)).toEqual(blank);
    expect(validateStep(2, blank, {})).toHaveProperty(['presentation.title']);
  });

  it('uses a form-level error for unknown locations and propagates unexpected errors', async () => {
    const parse = () => {
      throw new ProtocolError('unknown object');
    };
    expect(await schemaResolver(parse)({}, undefined, options)).toEqual({
      values: {},
      errors: { root: { schema: fieldError } },
    });
    const bug = new Error('Unexpected parser failure');
    const unexpected = () => {
      throw bug;
    };
    expect(() => schemaResolver(unexpected)({}, undefined, options)).toThrow(bug);
  });
});
