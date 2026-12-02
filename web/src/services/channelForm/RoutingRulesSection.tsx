import { useId } from 'react';
import { Button } from '../../ui/Button';
import { ConsumerTargetsField } from './ConsumerTargetsField';
import { Section, StringList, TextField, Toggle } from './Fields';
import { object, optional, records, strings, type Fields } from './model';
import {
  activityKinds,
  channelConsumers,
  effectiveMaxTargets,
  isActivityKind,
  maxRuleIdLength,
  maxRoutingRules,
  nextRuleId,
  routingRulesValidation,
  ruleIdPattern,
  type ActivityKind,
  type RuleValidation,
} from './routingValidation';
import { useServerFieldError } from './ValidationPath';

const activityKindLabels: Record<ActivityKind, string> = {
  message: 'Message',
  command: 'Command',
  interaction: 'Interaction',
  event: 'Event',
};

const ruleMatchLists = [
  ['sources', 'Source IDs'],
  ['chats', 'Chat IDs'],
  ['senders', 'Sender IDs'],
  ['event_types', 'Event types'],
  ['event_sources', 'Event origins'],
] as const;

function ActivityKindsField({
  ruleIndex,
  value,
  validation,
  onChange,
}: {
  ruleIndex: number;
  value: unknown;
  validation: RuleValidation;
  onChange: (next: unknown[]) => void;
}) {
  const path = `/routing/rules/${ruleIndex}/when/kinds`;
  const errorId = useId();
  const serverError = useServerFieldError(path, true);
  const error = validation.kinds ?? serverError;
  const raw = Array.isArray(value) ? value : [];
  const selected = new Set(raw.filter(isActivityKind));
  return (
    <Section title={`Rule ${ruleIndex + 1} Activity kinds`} path={path}>
      {error ? (
        <p id={errorId} className="channel-field-error">
          {error}
        </p>
      ) : null}
      {activityKinds.map((kind) => (
        <Toggle
          key={kind}
          label={activityKindLabels[kind]}
          value={selected.has(kind)}
          invalid={Boolean(error)}
          describedBy={error ? errorId : undefined}
          onChange={(checked) => {
            if (checked) onChange(selected.has(kind) ? [...raw] : [...raw, kind]);
            else onChange(raw.filter((item) => item !== kind));
          }}
        />
      ))}
      {validation.invalidKinds.map(({ index: itemIndex, value: invalidValue }) => (
        <div
          className="channel-form-row"
          key={`${itemIndex}-${invalidValue}`}
          data-validation-path={`${path}/${itemIndex}`}
        >
          <span className="channel-field-error">
            Unsupported activity kind: {invalidValue || '(empty)'}
          </span>
          <Button
            onClick={() => onChange(raw.filter((_, i) => i !== itemIndex))}
            aria-label={`Remove Rule ${ruleIndex + 1} unsupported activity kind ${itemIndex + 1}`}
          >
            Remove
          </Button>
        </div>
      ))}
    </Section>
  );
}

export function RoutingRulesSection({
  value,
  onChange,
}: {
  value: Fields;
  onChange: (next: Fields) => void;
}) {
  const rules = records(value.rules);
  const consumers = channelConsumers(value);
  const maxTargets = effectiveMaxTargets(value);
  const validation = routingRulesValidation(value);
  const rulesErrorId = useId();
  const serverRulesError = useServerFieldError('/routing/rules');
  const rulesError = validation.rulesError ?? serverRulesError;
  const setRules = (next: Fields[]) => onChange(optional(value, 'rules', next));
  const updateRule = (index: number, next: Fields) =>
    setRules(rules.map((rule, i) => (i === index ? next : rule)));

  return (
    <Section title="Routing rules" path="/routing/rules">
      <p className="channel-field-hint">
        Rules run in order. The first match chooses the consumers. Empty match fields allow any
        value.
      </p>
      {rulesError ? (
        <p id={rulesErrorId} className="channel-field-error">
          {rulesError}
        </p>
      ) : null}
      {rules.map((rule, index) => {
        const when = object(rule.when);
        const ruleErrors = validation.rules[index] ?? { invalidKinds: [], targetItems: [] };
        return (
          <Section key={index} title={`Rule ${index + 1}`} path={`/routing/rules/${index}`}>
            <TextField
              path={`/routing/rules/${index}/id`}
              label={`Rule ${index + 1} ID`}
              value={rule.id}
              minLength={1}
              maxLength={maxRuleIdLength}
              pattern={ruleIdPattern}
              validationMessage={ruleErrors.id}
              onChange={(id) => updateRule(index, { ...rule, id })}
              required
            />
            <StringList
              path={`/routing/rules/${index}/when/sources`}
              label={`Rule ${index + 1} Source IDs`}
              value={strings(when.sources)}
              onChange={(sources) => updateRule(index, { ...rule, when: { ...when, sources } })}
            />
            <ActivityKindsField
              ruleIndex={index}
              value={when.kinds}
              validation={ruleErrors}
              onChange={(kinds) => updateRule(index, { ...rule, when: { ...when, kinds } })}
            />
            {ruleMatchLists.slice(1).map(([key, label]) => (
              <StringList
                key={key}
                path={`/routing/rules/${index}/when/${key}`}
                label={`Rule ${index + 1} ${label}`}
                value={strings(when[key])}
                onChange={(v) => updateRule(index, { ...rule, when: { ...when, [key]: v } })}
              />
            ))}
            <ConsumerTargetsField
              path={`/routing/rules/${index}/targets`}
              label={`Rule ${index + 1} target IDs`}
              value={rule.targets}
              consumers={consumers}
              maxTargets={maxTargets}
              validation={{ error: ruleErrors.targets, itemErrors: ruleErrors.targetItems }}
              onChange={(targets) => updateRule(index, { ...rule, targets })}
            />
            <div className="service-actions">
              <Button
                disabled={index === 0}
                onClick={() => {
                  const next = [...rules];
                  [next[index - 1], next[index]] = [next[index]!, next[index - 1]!];
                  setRules(next);
                }}
              >
                Move rule {index + 1} up
              </Button>
              <Button onClick={() => setRules(rules.filter((_, i) => i !== index))}>
                Remove rule {index + 1}
              </Button>
            </div>
          </Section>
        );
      })}
      <Button
        aria-describedby={rulesError ? rulesErrorId : undefined}
        disabled={rules.length >= maxRoutingRules}
        onClick={() =>
          setRules([
            ...rules,
            {
              id: nextRuleId(rules),
              when: {},
              targets: ['default'],
            },
          ])
        }
      >
        Add routing rule
      </Button>
    </Section>
  );
}
