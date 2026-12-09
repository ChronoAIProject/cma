import { triggerContent } from '../../api-client/trigger-authoring/types';
import { ChannelCreateRequestSchema } from '../../api-client/cmaeg/types/channels';
import { act, renderHook } from '@testing-library/react';
import { useForm, type ResolverOptions } from 'react-hook-form';
import { describe, expect, it } from 'vitest';
import { setFormIssues, structuredResolver, triggerFormStep } from './structuredResolver';
import { validationResult, type FormIssue } from './structuredValidation';
import {
  channelValues,
  triggerContentStep,
  triggerValues,
  channelIssues,
  triggerContentIssues,
} from './structuredValidation.fixture';

type Values = Record<string, unknown>;
const options: ResolverOptions<Values> = {
  fields: {},
  shouldUseNativeValidation: false,
  criteriaMode: 'all',
};

describe('structured React Hook Form resolver', () => {
  it('returns every message at nested indices and preserves list and child errors', async () => {
    const value = { rows: [{}, {}] };
    const issues: FormIssue[] = [
      { path: ['rows'], code: 'length', message: 'Check the list.' },
      { path: ['rows', 1, 'name'], code: 'required', message: 'Enter a name.' },
      { path: ['rows', 1, 'name'], code: 'format', message: 'Use a shorter name.' },
      { path: ['rows', 1, 'name'], code: 'format', message: 'Use letters.' },
    ];
    const result = await structuredResolver(
      (input: unknown) => input as Values,
      () => issues,
    )(value, undefined, options);
    expect(result.values).toEqual({});
    expect(result.errors).toMatchObject({
      rows: {
        root: { type: 'length', message: 'Check the list.' },
        1: {
          name: {
            type: 'required',
            message: 'Enter a name.',
            types: { required: 'Enter a name.', format: ['Use a shorter name.', 'Use letters.'] },
          },
        },
      },
    });
  });

  it('retains group issues, root issues and ordinary discriminator fields', async () => {
    const issues: FormIssue[] = [
      { path: ['source'], code: 'group', message: 'Check source.' },
      { path: ['source', 'type'], code: 'kind', message: 'Choose source type.' },
      { path: [], code: 'server', message: 'Check form.' },
      { path: ['invalid.key'], code: 'unknown', message: 'Private detail' },
    ];
    const result = await structuredResolver(
      (input: unknown) => input as Values,
      () => issues,
    )({ source: { type: '', name: '' } }, undefined, { ...options, names: ['source.name'] });
    expect(result.errors).toMatchObject({
      source: {
        root: { message: 'Check source.' },
        type: { message: 'Choose source type.' },
        name: { message: 'Check source.' },
      },
      root: { validation: { types: { server: 'Check form.', schema: 'Check this value.' } } },
    });
    expect(JSON.stringify(result.errors)).not.toContain('Private detail');
  });

  it('does not return true for the later field when an earlier field is invalid', async () => {
    const defaults = triggerValues();
    const { result } = renderHook(() =>
      useForm<Values>({
        defaultValues: {
          ...defaults,
          presentation: { ...defaults.presentation, title: 3 },
          first_message: false,
        },
        resolver: structuredResolver(triggerContent, triggerContentIssues),
      }),
    );
    result.current.register('first_message');
    let valid = true;
    await act(async () => {
      valid = await result.current.trigger('first_message');
    });
    expect(valid).toBe(false);
    expect(result.current.getFieldState('first_message').error?.message).toBe('Check this value.');
  });

  it('blocks named trigger on an opaque wire issue even when the named field has no explicit issue', async () => {
    const { result } = renderHook(() =>
      useForm<Values>({
        defaultValues: { ...channelValues(), schema_version: null },
        resolver: structuredResolver(ChannelCreateRequestSchema, channelIssues),
      }),
    );
    result.current.register('schema_version');
    let valid = true;
    await act(async () => {
      valid = await result.current.trigger('schema_version');
    });
    expect(valid).toBe(false);
    expect(result.current.getFieldState('schema_version').error?.message).toBe('Check this value.');
  });

  it('validates only the selected wizard step and leaves errors belonging to other steps intact', () => {
    const { result } = renderHook(() =>
      useForm<Values>({
        defaultValues: { ...triggerValues(), target: null, first_message: false },
        resolver: structuredResolver(triggerContent, triggerContentIssues),
      }),
    );
    act(() => result.current.setError('target', { type: 'schema', message: 'Check target.' }));
    act(() => expect(triggerFormStep(result.current, triggerContentStep)).toBe(false));
    expect(result.current.getFieldState('first_message').error?.message).toBe('Check this value.');
    expect(result.current.getFieldState('target').error?.message).toBe('Check target.');
    act(() => result.current.setValue('first_message', 'Hello'));
    act(() => expect(triggerFormStep(result.current, triggerContentStep)).toBe(true));
    expect(result.current.getFieldState('first_message').error).toBeUndefined();
    expect(result.current.getFieldState('target').error?.message).toBe('Check target.');
  });

  it('rejects unlocated step failures and binds structured server errors to fields', () => {
    const { result } = renderHook(() => useForm<Values>({ defaultValues: channelValues() }));
    act(() =>
      expect(
        triggerFormStep(result.current, {
          fields: ['sources'],
          validate: (input) =>
            validationResult(input, [
              { path: ['profile'], code: 'wrong_scope', message: 'Check form.' },
            ]),
        }),
      ).toBe(false),
    );
    expect(result.current.getFieldState('sources').invalid).toBe(true);
    act(() =>
      setFormIssues(result.current, [
        { path: ['sources', 1, 'bot_id'], code: 'server', message: 'Choose another bot.' },
        { path: [], code: 'server', message: 'Try again.' },
      ]),
    );
    expect(result.current.getFieldState('sources.1.bot_id').error?.message).toBe(
      'Choose another bot.',
    );
  });
});
