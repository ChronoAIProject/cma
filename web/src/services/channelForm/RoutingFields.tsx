import { ConsumerTargetsField } from './ConsumerTargetsField';
import { Choice, NumberField, Section, StringList, TextField, Toggle } from './Fields';
import { RoutingRulesSection } from './RoutingRulesSection';
import { object, optional, strings, type Fields } from './model';
import {
  consumerNameError,
  consumerNamePattern,
  routingLimitErrors,
  routingLimits,
  replyLabelError,
  telegramReplyUnavailable,
  channelConsumers,
  defaultTargetsValidation,
  effectiveMaxTargets,
} from '../studio/contracts/routing';

export function ConsumerPolicyFields({
  value,
  onChange,
  path,
}: {
  value: Fields;
  onChange: (v: Fields) => void;
  path?: string;
}) {
  const reply = object(value.reply),
    publish = object(value.publish);
  const set = (key: string, next: unknown) => onChange(optional(value, key, next));
  return (
    <Section
      title="Consumer policy"
      description="Control how this agent is addressed, which senders it accepts, and how it replies."
    >
      <TextField
        path={path ? `${path}/name` : undefined}
        label="Consumer name"
        value={value.name}
        onChange={(v) => set('name', v)}
        minLength={2}
        maxLength={32}
        pattern={consumerNamePattern}
        validationMessage={consumerNameError(value.name)}
        required
      />
      <TextField
        path={path ? `${path}/label` : undefined}
        label="Reply display name"
        validationMessage={replyLabelError(value.label)}
        value={value.label}
        onChange={(v) => set('label', v || undefined)}
      />
      <Toggle
        label="Allow mentions and direct addressing"
        value={value.mentionable ?? true}
        onChange={(v) => set('mentionable', v)}
      />
      <Choice
        label="Events from agents and services"
        value={value.non_human == null ? 'inherit' : value.non_human ? 'allow' : 'deny'}
        options={[
          { value: 'inherit', label: 'Provider default' },
          { value: 'allow', label: 'Accept' },
          { value: 'deny', label: 'Ignore' },
        ]}
        onChange={(v) => set('non_human', v === 'inherit' ? undefined : v === 'allow')}
      />
      <Choice
        label="Automatic final replies"
        value={reply.auto_final == null ? 'inherit' : reply.auto_final ? 'on' : 'off'}
        options={[
          { value: 'inherit', label: 'Channel default' },
          { value: 'on', label: 'On' },
          { value: 'off', label: 'Off' },
        ]}
        onChange={(v) =>
          set('reply', optional(reply, 'auto_final', v === 'inherit' ? undefined : v === 'on'))
        }
      />
      <Choice
        label="Consumer reply destination"
        value={reply.destination ?? 'origin'}
        options={[
          { value: 'origin', label: 'Original conversation' },
          { value: 'default', label: 'Channel default destination' },
        ]}
        onChange={(destination) => set('reply', { ...reply, destination })}
      />
      <Toggle
        label="Allow event handoffs"
        value={publish.enabled}
        onChange={(enabled) => set('publish', { ...publish, enabled })}
      />
      {publish.enabled === true ? (
        <StringList
          label="Handoff consumer IDs"
          value={strings(publish.targets)}
          onChange={(targets) => set('publish', { ...publish, targets })}
        />
      ) : null}
    </Section>
  );
}
export function RoutingFields({
  value,
  sources,
  onChange,
  limitErrors,
}: {
  value: Fields;
  sources: unknown;
  onChange: (v: Fields) => void;
  limitErrors: ReturnType<typeof routingLimitErrors>;
}) {
  const addressing = object(value.addressing),
    events = object(value.agent_events),
    destination = object(value.default_reply);
  const consumers = channelConsumers(value);
  const maxTargets = effectiveMaxTargets(value);
  const defaultTargets = defaultTargetsValidation(value);
  const telegramUnavailable = telegramReplyUnavailable(sources);
  const set = (key: string, next: unknown) => onChange(optional(value, key, next));
  return (
    <>
      <Section
        title="Event routing"
        description="Choose the default recipients and how a sender can address a particular agent."
      >
        <ConsumerTargetsField
          path="/routing/default_targets"
          label="Default consumer IDs"
          value={value.default_targets}
          consumers={consumers}
          maxTargets={maxTargets}
          validation={defaultTargets}
          requireReady
          onChange={(v) => set('default_targets', v)}
        />
        <NumberField
          path="/routing/max_targets"
          label="Maximum consumers per event"
          value={value.max_targets ?? 4}
          onChange={(v) => set('max_targets', v)}
          min={1}
          max={routingLimits.max_targets}
          validationMessage={limitErrors.max_targets}
        />
        <Choice
          label="Reply labels"
          value={value.reply_label ?? 'auto'}
          options={['auto', 'always', 'never']}
          onChange={(v) => set('reply_label', v)}
        />
        {(
          [
            ['mentions', 'Route by @name mentions'],
            ['command', 'Route by /to commands'],
            ['event_field', 'Route by event target field'],
            ['unknown_target_notice', 'Explain unknown targets'],
          ] as const
        ).map(([key, label]) => (
          <Toggle
            key={key}
            label={label}
            value={addressing[key] ?? true}
            onChange={(v) => set('addressing', { ...addressing, [key]: v })}
          />
        ))}
      </Section>
      <RoutingRulesSection value={value} onChange={onChange} />
      <Section
        title="Default reply destination"
        description="Used when a consumer chooses the channel default instead of replying to the original conversation."
      >
        <Choice
          label="Default reply type"
          value={destination.type ?? ''}
          options={[
            { value: '', label: 'None' },
            { value: 'telegram_chat', label: 'Telegram chat', unavailable: telegramUnavailable },
            { value: 'relay_conversation', label: 'NyxID conversation' },
            { value: 'sinks', label: 'Channel result webhooks' },
          ]}
          onChange={(type) =>
            set(
              'default_reply',
              !type
                ? undefined
                : type === 'sinks'
                  ? { type }
                  : type === 'telegram_chat'
                    ? { type, source_id: 'telegram', chat_id: '' }
                    : { type, source_id: 'relay_telegram', route_id: '' },
            )
          }
        />
        {['telegram_chat', 'relay_conversation'].includes(String(destination.type)) ? (
          <TextField
            path="/routing/default_reply/source_id"
            label="Reply source ID"
            value={destination.source_id}
            hint={destination.type === 'telegram_chat' ? telegramUnavailable : undefined}
            onChange={(source_id) => set('default_reply', { ...destination, source_id })}
            required
          />
        ) : null}
        {destination.type === 'telegram_chat' ? (
          <>
            <TextField
              label="Reply chat ID"
              value={destination.chat_id}
              onChange={(chat_id) => set('default_reply', { ...destination, chat_id })}
              required
            />
            <TextField
              label="Reply thread ID"
              value={destination.thread_id}
              onChange={(v) =>
                set('default_reply', optional(destination, 'thread_id', v || undefined))
              }
            />
          </>
        ) : null}
        {destination.type === 'relay_conversation' ? (
          <TextField
            label="Reply route ID"
            value={destination.route_id}
            onChange={(route_id) => set('default_reply', { ...destination, route_id })}
            required
          />
        ) : null}
      </Section>
      <Section
        title="Agent event limits"
        description="Bound handoffs between agents to avoid loops and excessive message traffic."
      >
        <NumberField
          label="Maximum handoff hops"
          value={events.max_hops ?? 2}
          min={1}
          max={routingLimits.max_hops}
          validationMessage={limitErrors.max_hops}
          onChange={(max_hops) =>
            set('agent_events', {
              per_consumer_per_minute: 10,
              per_channel_per_minute: 30,
              ...events,
              max_hops,
            })
          }
        />
        <NumberField
          label="Events per consumer per minute"
          value={events.per_consumer_per_minute ?? 10}
          min={1}
          max={routingLimits.per_consumer_per_minute}
          validationMessage={limitErrors.per_consumer_per_minute}
          onChange={(per_consumer_per_minute) =>
            set('agent_events', {
              max_hops: 2,
              per_channel_per_minute: 30,
              ...events,
              per_consumer_per_minute,
            })
          }
        />
        <NumberField
          label="Events per channel per minute"
          value={events.per_channel_per_minute ?? 30}
          min={1}
          max={routingLimits.per_channel_per_minute}
          validationMessage={limitErrors.per_channel_per_minute}
          onChange={(per_channel_per_minute) =>
            set('agent_events', {
              max_hops: 2,
              per_consumer_per_minute: 10,
              ...events,
              per_channel_per_minute,
            })
          }
        />
      </Section>
    </>
  );
}
