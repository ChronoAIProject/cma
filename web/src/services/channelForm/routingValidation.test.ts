import { describe, expect, it } from 'vitest';
import { fieldError } from './fieldErrors';
import {
  activityKindError,
  activityKindErrorMessage,
  activityKinds,
  consumerIdError,
  consumerIdErrorMessage,
  duplicateRuleIdErrorMessage,
  duplicateTargetErrorMessage,
  emptyTargetsErrorMessage,
  maxKindsErrorMessage,
  maxRoutingRulesErrorMessage,
  maxTargetsOverflowMessage,
  nextRuleId,
  routingRulesValidation,
  ruleIdError,
  ruleIdErrorMessage,
  unknownTargetErrorMessage,
} from './routingValidation';

const reviewerId = 'csm_0123456789ab';
const nyxId = 'csm_abcdef012345';
const unknownId = 'csm_0000000000ff';

// Mirrors api/crates/cmaeg-core/tests/consumer_view.rs and routing_policy/{rules,shapes}.rs.
describe('ruleIdError', () => {
  it.each(['a', '1', 'lark-ops_2', 'rule_0123456789ab', 'r'.repeat(32)])(
    'accepts valid RuleId %j',
    (value) => {
      expect(ruleIdError(value)).toBeUndefined();
    },
  );

  it.each([
    '',
    '   ',
    'Rule',
    'RULE_1',
    'rule.1',
    'rule 1',
    ' rule',
    'rule ',
    'rüle',
    'r'.repeat(33),
    undefined,
    null,
  ])('rejects invalid RuleId %j', (value) => {
    expect(ruleIdError(value)).toBe(ruleIdErrorMessage);
  });

  it('generates valid unique rule IDs within the 32-character limit', () => {
    const existing = [{ id: 'rule_existing' }];
    const generated = nextRuleId(existing);
    expect(generated.length).toBeLessThanOrEqual(32);
    expect(ruleIdError(generated)).toBeUndefined();
    expect(generated).not.toBe('rule_existing');
  });
});

describe('activityKindError', () => {
  it.each(activityKinds)('accepts closed-vocabulary ActivityKindName %j', (value) => {
    expect(activityKindError(value)).toBeUndefined();
  });

  it.each(['', '   ', 'not-a-kind', 'reaction', 'Message', 'EVENT', 'message ', undefined, null])(
    'rejects invalid ActivityKindName %j',
    (value) => {
      expect(activityKindError(value)).toBe(activityKindErrorMessage);
    },
  );
});

describe('consumerIdError', () => {
  it.each(['default', reviewerId, 'csm_abcdefabcdef'])('accepts valid ConsumerId %j', (value) => {
    expect(consumerIdError(value)).toBeUndefined();
  });

  it.each([
    'missing_consumer',
    'csm_ABCDEF012345',
    'csm_0123456789a',
    'csm_0123456789abc',
    'csm_0123456789ag',
    'Default',
    '',
    'csm_',
    'csm_0123456789ab\x1f',
    ' default',
    'default ',
    undefined,
    null,
  ])('rejects invalid ConsumerId %j', (value) => {
    expect(consumerIdError(value)).toBe(consumerIdErrorMessage);
  });
});

describe('routingRulesValidation', () => {
  const baseRouting = () => ({
    version: 1,
    default_consumer: { name: 'lead' },
    consumers: [
      { id: reviewerId, name: 'reviewer', pending: false },
      { id: nyxId, name: 'nyx', pending: true },
    ],
    default_targets: ['default'],
    max_targets: 2,
    rules: [],
  });

  it('accepts valid rules including pending consumers and all four activity kinds', () => {
    const result = routingRulesValidation({
      ...baseRouting(),
      rules: [
        {
          id: 'lark-ops_1',
          when: { kinds: ['message', 'command', 'interaction', 'event'] },
          targets: ['default', nyxId],
        },
        {
          id: 'fallback',
          when: {},
          targets: [reviewerId],
        },
      ],
    });
    expect(result.hasErrors).toBe(false);
    expect(result.rulesError).toBeUndefined();
    expect(result.rules).toEqual([
      {
        id: undefined,
        kinds: undefined,
        invalidKinds: [],
        targets: undefined,
        targetItems: [undefined, undefined],
      },
      {
        id: undefined,
        kinds: undefined,
        invalidKinds: [],
        targets: undefined,
        targetItems: [undefined],
      },
    ]);
  });

  it('rejects duplicate rule IDs and more than 32 rules', () => {
    const duplicate = routingRulesValidation({
      ...baseRouting(),
      rules: [
        { id: 'ops', when: {}, targets: ['default'] },
        { id: 'ops', when: {}, targets: [reviewerId] },
      ],
    });
    expect(duplicate.hasErrors).toBe(true);
    expect(duplicate.rules[0]?.id).toBe(duplicateRuleIdErrorMessage);
    expect(duplicate.rules[1]?.id).toBe(duplicateRuleIdErrorMessage);

    const tooMany = routingRulesValidation({
      ...baseRouting(),
      rules: Array.from({ length: 33 }, (_, i) => ({
        id: `r${i}`,
        when: {},
        targets: ['default'],
      })),
    });
    expect(tooMany.hasErrors).toBe(true);
    expect(tooMany.rulesError).toBe(maxRoutingRulesErrorMessage);
  });

  it('rejects unexpected activity kinds and > 64 kind entries', () => {
    const invalidKind = routingRulesValidation({
      ...baseRouting(),
      rules: [{ id: 'a', when: { kinds: ['message', 'not-a-kind'] }, targets: ['default'] }],
    });
    expect(invalidKind.hasErrors).toBe(true);
    expect(invalidKind.rules[0]?.kinds).toBe(activityKindErrorMessage);
    expect(invalidKind.rules[0]?.invalidKinds).toEqual([{ index: 1, value: 'not-a-kind' }]);

    const tooManyKinds = routingRulesValidation({
      ...baseRouting(),
      rules: [
        {
          id: 'a',
          when: { kinds: Array.from({ length: 65 }, () => 'event') },
          targets: ['default'],
        },
      ],
    });
    expect(tooManyKinds.hasErrors).toBe(true);
    expect(tooManyKinds.rules[0]?.kinds).toBe(maxKindsErrorMessage);
  });

  it('rejects invalid-syntax, unknown, duplicate, empty, and max_targets-overflow targets', () => {
    const cases = [
      {
        targets: [],
        listError: emptyTargetsErrorMessage,
        itemErrors: [],
      },
      {
        targets: ['missing_consumer'],
        listError: undefined,
        itemErrors: [consumerIdErrorMessage],
      },
      {
        targets: [unknownId],
        listError: undefined,
        itemErrors: [unknownTargetErrorMessage],
      },
      {
        targets: ['default', 'default'],
        listError: undefined,
        itemErrors: [undefined, duplicateTargetErrorMessage],
      },
      {
        targets: [reviewerId, reviewerId],
        listError: undefined,
        itemErrors: [undefined, duplicateTargetErrorMessage],
      },
      {
        targets: ['default', reviewerId, nyxId],
        listError: maxTargetsOverflowMessage(2),
        itemErrors: [undefined, undefined, undefined],
      },
    ];

    for (const testCase of cases) {
      const result = routingRulesValidation({
        ...baseRouting(),
        rules: [{ id: 'a', when: {}, targets: testCase.targets }],
      });
      expect(result.hasErrors).toBe(true);
      expect(result.rules[0]?.targets).toBe(testCase.listError);
      expect(result.rules[0]?.targetItems).toEqual(testCase.itemErrors);
    }
  });

  it('defaults max_targets to 4 when omitted', () => {
    const extraConsumers = Array.from({ length: 4 }, (_, i) => ({
      id: `csm_00000000000${i}`,
      name: `c${i}`,
    }));
    const result = routingRulesValidation({
      version: 1,
      default_consumer: { name: 'default' },
      consumers: extraConsumers,
      rules: [
        {
          id: 'fanout',
          when: {},
          targets: ['default', ...extraConsumers.map((c) => c.id)],
        },
      ],
    });
    expect(result.hasErrors).toBe(true);
    expect(result.rules[0]?.targets).toBe(maxTargetsOverflowMessage(4));
  });
});

describe('fieldError routing rule pointer labels', () => {
  it.each([
    ['/routing/rules: at most 32 rules', 'Routing rules', 'at most 32 rules'],
    ['/routing/rules/1/id: must be a unique rule id', 'Rule 2 ID', 'must be a unique rule id'],
    [
      '/routing/rules/0/targets: must name 1 to max_targets known consumers',
      'Rule 1 target IDs',
      'must name 1 to max_targets known consumers',
    ],
    ['/routing/rules/0/targets/1: invalid consumer', 'Rule 1 target IDs 2', 'invalid consumer'],
    [
      '/routing/rules/0/when/kinds: must contain at most 64 entries',
      'Rule 1 Activity kinds',
      'must contain at most 64 entries',
    ],
    [
      '/routing/rules/0/when/kinds/0: unsupported kind',
      'Rule 1 Activity kinds',
      'unsupported kind',
    ],
    [
      '/routing/rules/0/when/chats/2: must contain at least 1 bytes',
      'Rule 1 Chat IDs 3',
      'must contain at least 1 bytes',
    ],
    ['/routing/max_targets: must be 1 to 8', 'Maximum consumers per event', 'must be 1 to 8'],
  ])('maps %s to %s', (raw, expectedLabel, expectedMessage) => {
    expect(fieldError(raw)).toMatchObject({ label: expectedLabel, message: expectedMessage });
  });
});
