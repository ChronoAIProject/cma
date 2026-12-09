import { useId, useMemo, useRef } from 'react';
import { Button } from '../../ui/Button';
import { useEditableList } from '../../ui/focus/useEditableList';
import { useFocusRecovery } from '../../ui/focus/useFocusRecovery';
import { usePresenceExiting } from '../../ui/Presence';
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
  ['chats', 'Chat IDs'],
  ['senders', 'Sender IDs'],
  ['event_types', 'Event types'],
  ['event_sources', 'Event origins'],
] as const;

function wildcardError(value: string) {
  const star = value.indexOf('*');
  if (star !== -1 && star !== value.length - 1)
    return 'Use a single trailing asterisk for a prefix match, such as qa.order.*.';
}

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
          groupErrorId={error ? errorId : undefined}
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
  const rules = useMemo(() => records(value.rules), [value.rules]);
  const consumers = channelConsumers(value);
  const maxTargets = effectiveMaxTargets(value);
  const validation = routingRulesValidation(value);
  const rulesErrorId = useId();
  const serverRulesError = useServerFieldError('/routing/rules');
  const rulesError = validation.rulesError ?? serverRulesError;
  const rootRef = useRef<HTMLFieldSetElement>(null);
  const addButton = useRef<HTMLButtonElement>(null);
  const exiting = usePresenceExiting();
  const list = useEditableList(
    rules,
    (next) => onChange(optional(value, 'rules', next)),
    // The form copies its JSON draft when applying a change.
    (left, right) => JSON.stringify(left) === JSON.stringify(right),
  );
  const updateRule = list.update;
  const { itemRef } = useFocusRecovery({
    rootRef,
    keys: list.keys,
    fallbackRef: addButton,
    active: !exiting,
  });

  return (
    <Section key={list.scope} title="Routing rules" path="/routing/rules" focusRootRef={rootRef}>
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
        const key = list.keys[index]!;
        const when = object(rule.when);
        const ruleErrors = validation.rules[index] ?? { invalidKinds: [], targetItems: [] };
        return (
          <Section
            key={key}
            title={`Rule ${index + 1}`}
            path={`/routing/rules/${index}`}
            focusItemRef={itemRef(key)}
          >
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
            {ruleMatchLists.map(([key, label]) => (
              <StringList
                key={key}
                path={`/routing/rules/${index}/when/${key}`}
                label={`Rule ${index + 1} ${label}`}
                value={strings(when[key])}
                itemValidationMessage={
                  key === 'event_types' || key === 'event_sources' ? wildcardError : undefined
                }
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
              <Button disabled={index === 0} onClick={() => list.moveUp(index)}>
                Move rule {index + 1} up
              </Button>
              <Button onClick={() => list.remove(index)}>Remove rule {index + 1}</Button>
            </div>
          </Section>
        );
      })}
      <Button
        ref={addButton}
        aria-describedby={rulesError ? rulesErrorId : undefined}
        disabled={rules.length >= maxRoutingRules}
        onClick={() => list.add({ id: nextRuleId(rules), when: {}, targets: ['default'] })}
      >
        Add routing rule
      </Button>
    </Section>
  );
}
