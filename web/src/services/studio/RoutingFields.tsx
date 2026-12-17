import { useId, useMemo, useRef } from 'react';
import { Button } from '../../ui/Button';
import { useEditableList } from '../../ui/focus/useEditableList';
import { useFocusRecovery } from '../../ui/focus/useFocusRecovery';
import { usePresenceExiting } from '../../ui/Presence';
import { Choice, NumberField, Section, StringList, TextField, Toggle } from './FieldControls';
import { object, records, strings, text } from '../channelForm/model';
import { useServerFieldError } from './FieldIssues';
import {
  activityKinds,
  channelConsumers,
  consumerIdError,
  consumerNameError,
  consumerNamePattern,
  defaultTargetsValidation,
  effectiveMaxTargets,
  formatConsumerOption,
  maxRoutingRules,
  maxRuleIdLength,
  nextRuleId,
  replyLabelError,
  routingLimitErrors,
  routingLimits,
  routingRulesValidation,
  ruleIdPattern,
  telegramReplyUnavailable,
  wildcardError,
  type ConsumerTargetsValidation,
} from './contracts/routing';
import { bind, type EditorFields } from './StudioFields';
import { canonical } from './contracts/sources';

type BoundField = ReturnType<ReturnType<typeof bind>>;

function Targets({
  field,
  consumers,
  max,
  validation,
  ready = false,
}: {
  field: BoundField;
  consumers: ReturnType<typeof channelConsumers>;
  max: number;
  validation: Pick<ConsumerTargetsValidation, 'error' | 'itemErrors'>;
  ready?: boolean;
}) {
  const targets = Array.isArray(field.value) ? field.value.map(String) : [];
  const next = consumers.find(({ id, pending }) => (!ready || !pending) && !targets.includes(id));
  function options(target: string, index: number) {
    const result = consumers.map((consumer) => ({
      value: consumer.id,
      label: formatConsumerOption(consumer),
      unavailable:
        ready && consumer.pending
          ? 'Pending setup'
          : targets.some((id, position) => position !== index && id === consumer.id)
            ? 'Already targeted'
            : undefined,
    }));
    if (!result.some(({ value }) => value === target))
      result.push({
        value: target,
        label: target.trim() ? target : '(empty)',
        unavailable: consumerIdError(target) ? 'Invalid consumer ID' : 'Not attached',
      });
    return result;
  }
  return (
    <StringList
      {...field}
      value={targets}
      max={max}
      validationMessage={validation.error}
      itemValidationMessage={(_, index) => validation.itemErrors[index]}
      select={{
        options,
        next: next?.id,
        exhausted: ready
          ? 'All ready channel consumers are already targeted.'
          : 'All channel consumers are already targeted.',
      }}
    />
  );
}

export function ConsumerPolicyFields({
  value,
  onChange,
  path = '/routing/default_consumer',
}: EditorFields & { path?: string }) {
  const field = bind({ value, onChange }, path);
  const inherited = (key: string, label: string, labels: readonly [string, string, string]) => {
    const binding = field(key, label);
    return (
      <Choice
        {...binding}
        value={binding.value == null ? 'inherit' : binding.value ? 'on' : 'off'}
        options={[
          ...['inherit', 'on', 'off'].map((value, index) => ({ value, label: labels[index]! })),
        ]}
        onChange={(next) => binding.onChange(next === 'inherit' ? undefined : next === 'on')}
      />
    );
  };
  return (
    <Section title="Consumer policy">
      <TextField
        {...field('/name', 'Consumer name')}
        minLength={2}
        maxLength={32}
        pattern={consumerNamePattern}
        validationMessage={consumerNameError(value.name)}
        required
      />
      <TextField
        {...field('/label', 'Reply display name')}
        validationMessage={replyLabelError(value.label)}
      />
      <Toggle {...field('/mentionable', 'Allow mentions and direct addressing', true)} />
      {inherited('/non_human', 'Events from agents and services', [
        'Provider default',
        'Accept',
        'Ignore',
      ])}
      {inherited('/reply/auto_final', 'Automatic final replies', ['Channel default', 'On', 'Off'])}
      <Choice
        {...field('/reply/destination', 'Consumer reply destination', 'origin')}
        options={[
          { value: 'origin', label: 'Original conversation' },
          { value: 'default', label: 'Channel default destination' },
        ]}
      />
      <Toggle {...field('/publish/enabled', 'Allow event handoffs')} />
      {object(value.publish).enabled === true && (
        <StringList
          {...field('/publish/targets', 'Handoff consumer IDs')}
          value={strings(object(value.publish).targets)}
        />
      )}
    </Section>
  );
}

function ActivityKindFields({
  path,
  label,
  rule,
  value,
  change,
  error,
  invalid,
}: {
  path: string;
  label: string;
  rule: number;
  value: unknown[];
  change: (value: unknown[]) => void;
  error?: string;
  invalid?: readonly { index: number; value: string }[];
}) {
  const errorId = useId();
  const serverError = useServerFieldError(path, true);
  const message = error ?? serverError;
  return (
    <Section title={label} path={path}>
      {message && (
        <p id={errorId} className="channel-field-error">
          {message}
        </p>
      )}
      {activityKinds.map((kind) => (
        <Toggle
          key={kind}
          label={kind[0]!.toUpperCase() + kind.slice(1)}
          value={value.includes(kind)}
          groupErrorId={message ? errorId : undefined}
          onChange={(checked) =>
            change(checked ? [...value, kind] : value.filter((item) => item !== kind))
          }
        />
      ))}
      {invalid?.map(({ index, value: item }) => (
        <div key={index} className="channel-form-row" data-validation-path={path + '/' + index}>
          <span className="channel-field-error">
            Unsupported activity kind: {item || '(empty)'}
          </span>
          <Button
            variant="danger"
            size="sm"
            aria-label={`Remove Rule ${rule} unsupported activity kind ${index + 1}`}
            onClick={() => change(value.filter((_, position) => position !== index))}
          >
            Remove
          </Button>
        </div>
      ))}
    </Section>
  );
}

const matches = [
  ['chats', 'Chat IDs'],
  ['senders', 'Sender IDs'],
  ['event_types', 'Event types'],
  ['event_sources', 'Event origins'],
] as const;

export function RoutingFields({
  value,
  onChange,
  sources,
  limitErrors,
}: EditorFields & {
  sources: unknown;
  limitErrors: ReturnType<typeof routingLimitErrors>;
}) {
  const field = bind({ value, onChange }, '/routing');
  const consumers = channelConsumers(value);
  const max = effectiveMaxTargets(value);
  const rules = useMemo(() => records(value.rules), [value.rules]);
  const validation = routingRulesValidation(value);
  const serverRulesError = useServerFieldError('/routing/rules');
  const rulesError = validation.rulesError ?? serverRulesError;
  const rootRef = useRef<HTMLFieldSetElement>(null);
  const addButton = useRef<HTMLButtonElement>(null);
  const exiting = usePresenceExiting();
  const list = useEditableList(
    rules,
    field('/rules', '').onChange,
    (left, right) => canonical(left) === canonical(right),
  );
  const { itemRef } = useFocusRecovery({
    rootRef,
    keys: list.keys,
    fallbackRef: addButton,
    active: !exiting,
  });
  const destination = object(value.default_reply);
  const destinationType = field('/default_reply/type', 'Default reply type', '');
  const telegramUnavailable = telegramReplyUnavailable(sources);
  const eventDefaults = { max_hops: 2, per_consumer_per_minute: 10, per_channel_per_minute: 30 };
  return (
    <>
      <Section title="Event routing">
        <Targets
          field={field('/default_targets', 'Default consumer IDs')}
          consumers={consumers}
          max={max}
          validation={defaultTargetsValidation(value)}
          ready
        />
        <NumberField
          {...field('/max_targets', 'Maximum consumers per event', 4)}
          min={1}
          max={routingLimits.max_targets}
          validationMessage={limitErrors.max_targets}
        />
        <Choice
          {...field('/reply_label', 'Reply labels', 'auto')}
          options={['auto', 'always', 'never']}
        />
        {Object.entries({
          mentions: 'Route by @name mentions',
          command: 'Route by /to commands',
          event_field: 'Route by event target field',
          unknown_target_notice: 'Explain unknown targets',
        }).map(([key, label]) => (
          <Toggle key={key} {...field(`/addressing/${key}`, label, true)} />
        ))}
      </Section>
      <Section key={list.scope} title="Routing rules" path="/routing/rules" focusRootRef={rootRef}>
        <p className="channel-field-hint">
          Rules run in order. The first match chooses the consumers. Empty match fields allow any
          value.
        </p>
        {rulesError && <p className="channel-field-error">{rulesError}</p>}
        {rules.map((rule, index) => {
          const key = list.keys[index]!;
          const path = `/routing/rules/${index}`;
          const title = `Rule ${index + 1}`;
          const ruleField = bind(
            { value: rule, onChange: (next) => list.update(index, next) },
            path,
          );
          const kinds = ruleField('/when/kinds', `${title} Activity kinds`);
          const current = Array.isArray(kinds.value) ? kinds.value : [];
          const errors = validation.rules[index];
          return (
            <Section key={key} title={title} path={path} focusItemRef={itemRef(key)}>
              <TextField
                {...ruleField('/id', `${title} ID`)}
                minLength={1}
                maxLength={maxRuleIdLength}
                pattern={ruleIdPattern}
                validationMessage={errors?.id}
                required
              />
              <StringList
                {...ruleField('/when/sources', `${title} Source IDs`)}
                value={strings(object(rule.when).sources)}
              />
              <ActivityKindFields
                path={kinds.path}
                label={kinds.label}
                rule={index + 1}
                value={current}
                change={kinds.onChange}
                error={errors?.kinds}
                invalid={errors?.invalidKinds}
              />
              {matches.map(([name, label]) => {
                const match = ruleField(`/when/${name}`, `${title} ${label}`);
                return (
                  <StringList
                    key={name}
                    {...match}
                    value={strings(match.value)}
                    itemValidationMessage={name.startsWith('event_') ? wildcardError : undefined}
                  />
                );
              })}
              <Targets
                field={ruleField('/targets', `${title} target IDs`)}
                consumers={consumers}
                max={max}
                validation={{ error: errors?.targets, itemErrors: errors?.targetItems ?? [] }}
              />
              <div className="service-actions">
                <Button
                  variant="outline"
                  size="sm"
                  disabled={!index}
                  onClick={() => list.moveUp(index)}
                >
                  Move rule {index + 1} up
                </Button>
                <Button variant="danger" size="sm" onClick={() => list.remove(index)}>
                  Remove rule {index + 1}
                </Button>
              </div>
            </Section>
          );
        })}
        <Button
          variant="outline"
          size="sm"
          ref={addButton}
          disabled={rules.length >= maxRoutingRules}
          onClick={() => list.add({ id: nextRuleId(rules), when: {}, targets: ['default'] })}
        >
          Add routing rule
        </Button>
      </Section>
      <Section title="Default reply destination">
        <Choice
          {...destinationType}
          options={[
            { value: '', label: 'None' },
            { value: 'telegram_chat', label: 'Telegram chat', unavailable: telegramUnavailable },
            { value: 'relay_conversation', label: 'NyxID conversation' },
            { value: 'sinks', label: 'Channel result webhooks' },
          ]}
          onChange={(type) =>
            field('/default_reply', '').onChange(
              !type
                ? undefined
                : type === 'telegram_chat'
                  ? { type, source_id: 'telegram', chat_id: '' }
                  : type === 'relay_conversation'
                    ? { type, source_id: 'relay_telegram', route_id: '' }
                    : { type },
            )
          }
        />
        {['telegram_chat', 'relay_conversation'].includes(text(destination.type)) && (
          <TextField {...field('/default_reply/source_id', 'Reply source ID')} required />
        )}
        {destination.type === 'telegram_chat' && (
          <TextField {...field('/default_reply/chat_id', 'Reply chat ID')} required />
        )}
        {destination.type === 'telegram_chat' && (
          <TextField {...field('/default_reply/thread_id', 'Reply thread ID')} />
        )}
        {destination.type === 'relay_conversation' && (
          <TextField {...field('/default_reply/route_id', 'Reply route ID')} required />
        )}
      </Section>
      <Section title="Agent event limits">
        {(
          [
            ['max_hops', 'Maximum handoff hops'],
            ['per_consumer_per_minute', 'Events per consumer per minute'],
            ['per_channel_per_minute', 'Events per channel per minute'],
          ] as const
        ).map(([key, label]) => (
          <NumberField
            key={key}
            {...field(`/agent_events/${key}`, label, eventDefaults[key])}
            min={1}
            max={routingLimits[key]}
            validationMessage={limitErrors[key]}
            onChange={(next) =>
              field('/agent_events', '').onChange({
                ...eventDefaults,
                ...object(value.agent_events),
                [key]: next,
              })
            }
          />
        ))}
      </Section>
    </>
  );
}
