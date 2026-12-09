import { describe, expect, it } from 'vitest';
import { ProtocolError } from '../../api-client/errors';
import { object, text } from '../../api-client/schema';
import {
  checkSchema,
  validateSubmission,
  validationResult,
  type FormIssue,
} from './structuredValidation';
import {
  channelValues,
  triggerContentStep,
  triggerValues,
  validateChannelDraft,
  validateChannelUpdateDraft,
  validateTriggerDraft,
} from './structuredValidation.fixture';

describe('structured validation', () => {
  it('returns normalized parsed output and retains every issue on refusal', () => {
    const parse = object({ title: text });
    expect(validateSubmission(parse, { title: 'Title', extra: 1 }, [])).toEqual({
      valid: true,
      value: { title: 'Title' },
      issues: [],
    });
    const issues: FormIssue[] = [
      { path: ['title'], code: 'authoring', message: 'Choose a title.' },
    ];
    expect(validateSubmission(parse, { title: '' }, issues)).toEqual({ valid: false, issues });
    expect(validateSubmission(parse, { title: 12 }, issues)).toEqual({
      valid: false,
      issues: [{ path: [], code: 'schema', message: 'Check this value.' }, ...issues],
    });
    expect(validationResult({}, [])).toEqual({ valid: true, value: {}, issues: [] });
  });

  it('collects protocol refusals without disclosing parser text and rethrows unexpected faults', () => {
    const issues: FormIssue[] = [];
    const failure = () => {
      throw new ProtocolError('Untrusted input');
    };
    expect(checkSchema(issues, ['rows', 1, 'title'], failure, undefined)).toBeUndefined();
    expect(issues).toEqual([
      { path: ['rows', 1, 'title'], code: 'schema', message: 'Check this value.' },
    ]);
    expect(checkSchema(issues, ['title'], text, 'ok')).toBe('ok');
    const bug = new Error('Unexpected fault');
    const faultyParser = () => {
      throw bug;
    };
    expect(() => checkSchema(issues, [], faultyParser, undefined)).toThrow(bug);
    expect(() => validateSubmission(faultyParser, {}, issues)).toThrow(bug);
  });

  it('validates the representative Trigger content and Channel create/update shapes', () => {
    const trigger = triggerValues();
    expect(validateTriggerDraft(trigger)).toEqual({ valid: true, value: trigger, issues: [] });
    const channel = channelValues();
    expect(validateChannelDraft(channel)).toEqual({ valid: true, value: channel, issues: [] });
    const update = { ...channel, expected_version: 3 };
    expect(validateChannelUpdateDraft(update)).toEqual({ valid: true, value: update, issues: [] });
  });

  it('reports independent errors at nested and indexed Trigger fields', () => {
    const trigger = triggerValues();
    const values = {
      ...trigger,
      presentation: { ...trigger.presentation, title: '', theme: 5 },
      first_message: false,
      quick_messages: [trigger.quick_messages![0], { name: 1, description: 2, text: 3 }],
    };
    const result = validateTriggerDraft(values);
    expect(result.valid).toBe(false);
    expect(result.issues.map((issue) => issue.path)).toEqual(
      expect.arrayContaining([
        ['presentation', 'title'],
        ['presentation', 'theme'],
        ['first_message'],
        ['quick_messages', 1, 'name'],
        ['quick_messages', 1, 'description'],
        ['quick_messages', 1, 'text'],
      ]),
    );
    const step = triggerContentStep.validate({ ...values, target: null });
    expect(step.valid).toBe(false);
    expect(step.issues.map((issue) => issue.path)).toContainEqual(['first_message']);
    expect(triggerContentStep.validate({ ...trigger, target: null }).valid).toBe(true);
    expect(validateTriggerDraft({ ...trigger, target: null }).valid).toBe(false);
  });

  it('keeps both schema and authoring errors for the second Channel source', () => {
    const channel = channelValues();
    const values = {
      ...channel,
      profile: { ...channel.profile, model: { ...channel.profile.model, model: false } },
      sources: [channel.sources[0], { ...channel.sources[1], bot_id: 0 }],
    };
    for (const result of [
      validateChannelDraft(values),
      validateChannelUpdateDraft({ ...values, expected_version: 1 }),
    ]) {
      expect(result.valid).toBe(false);
      expect(
        result.issues
          .filter((issue) => issue.path.join('.') === 'sources.1.bot_id')
          .map((issue) => issue.code),
      ).toEqual(['schema', 'authoring']);
      expect(result.issues.map((issue) => issue.path)).toContainEqual([
        'profile',
        'model',
        'model',
      ]);
      expect(result.issues.map((issue) => issue.path)).not.toContainEqual(['sources', 0, 'bot_id']);
    }
  });

  it('returns indexed errors for non-object rows and rejects unknown wire failures', () => {
    const trigger = triggerValues();
    expect(
      triggerContentStep
        .validate({ ...trigger, quick_messages: [null, false] })
        .issues.map((issue) => issue.path),
    ).toContainEqual(['quick_messages', 1]);
    const channel = channelValues();
    expect(
      validateChannelDraft({ ...channel, sources: [null, false] }).issues.map(
        (issue) => issue.path,
      ),
    ).toContainEqual(['sources', 1]);
    expect(validateChannelDraft({ ...channel, schema_version: 'invalid' }).valid).toBe(false);
    expect(triggerContentStep.validate({ ...trigger, quick_messages: false }).valid).toBe(false);
  });
});
