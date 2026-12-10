import { Choice, Section, StringList, TextField, Toggle } from '../channelForm/Fields';
import { object, optional, strings, without } from '../channelForm/model';
import { useRelayCapabilities } from '../RelayCapabilities';
import {
  nativeDiscordUnavailable,
  nativeLarkUnavailable,
  nativeWhatsappUnavailable,
  type RelayAuthoringCapabilities,
} from './contracts/capabilities';
import { botIdMessage, larkIdentityMessage, telegramUsernameMessage } from './contracts/fields';
import { telegramMemberJoinGroupIds, telegramRelayJoinIdentityReady } from './contracts/sources';
import { AdvancedFields, bind, type EditorFields } from './StudioFields';

function nativeFlags(field: ReturnType<typeof bind>, authoring?: RelayAuthoringCapabilities) {
  return (
    capability: keyof RelayAuthoringCapabilities,
    key: string,
    label: string,
    optional = false,
  ) => {
    const option = field('/' + key, label);
    const allowed = authoring?.[capability] === true;
    if (optional && !allowed && option.value !== true) return null;
    return (
      <Toggle
        {...option}
        disabled={!allowed && option.value !== true}
        onChange={(enabled) => option.onChange(enabled || undefined)}
      />
    );
  };
}

export function TelegramMemberJoinFields({ value, onChange }: EditorFields) {
  const { authoring } = useRelayCapabilities();
  const relay = value.type === 'nyxid_relay';
  const enabled = relay
    ? authoring?.relay_telegram_member_joins_enabled
    : authoring?.native_telegram_member_joins_enabled;
  const selected = strings(value.member_join_chat_ids);
  const update = bind({ value, onChange })('/member_join_chat_ids', '').onChange;
  const ready = relay ? telegramRelayJoinIdentityReady(value) : value.message_events === true;
  const allowed = ready ? telegramMemberJoinGroupIds(value) : [];
  const groups = enabled ? [...new Set([...allowed, ...selected])] : selected;
  if (!enabled && !groups.length) return null;
  return (
    <Section title="Welcome new Telegram group members" path="member_join_chat_ids">
      <p className="channel-field-hint">
        Join events go to routing targets that accept non-human activity. Replies go to the group.
      </p>
      {!groups.length && (
        <p className="channel-field-hint">
          {relay
            ? 'Set the Telegram Bot ID and relay route. '
            : 'Enable message edits and reactions. '}
          Allow all senders and group messages and add group IDs under Chat admission.
        </p>
      )}
      {groups.map((id) => (
        <Toggle
          key={id}
          label={`Welcome new members in ${id}`}
          value={selected.includes(id)}
          disabled={
            !selected.includes(id) && (!enabled || !allowed.includes(id) || selected.length >= 16)
          }
          onChange={(checked) =>
            update(checked ? [...selected, id] : selected.filter((chat) => chat !== id))
          }
        />
      ))}
    </Section>
  );
}

export function TelegramFields({
  value,
  onChange,
  managedIdentity = false,
}: EditorFields & { managedIdentity?: boolean }) {
  const { authoring } = useRelayCapabilities();
  const field = bind({ value, onChange });
  const flags = nativeFlags(field, authoring);
  return (
    <>
      {managedIdentity ? (
        <p className="channel-field-hint">
          Bot {String(value.bot_id)}
          {value.bot_username ? ` (@${String(value.bot_username)})` : ''} is managed by this
          connection.
        </p>
      ) : (
        <>
          <TextField
            {...field('/bot_id', 'Bot ID')}
            validationMessage={botIdMessage(value.bot_id, 'telegram')}
            required
          />
          <TextField
            {...field('/bot_username', 'Bot username')}
            validationMessage={telegramUsernameMessage(value.bot_username)}
          />
        </>
      )}
      <AdvancedFields title="Telegram event rules">
        {flags(
          'native_telegram_topic_lifecycle_enabled',
          'topic_lifecycle',
          'Manage the original forum topic',
        )}
        {flags(
          'native_telegram_topic_creation_enabled',
          'topic_creation',
          'Create new forum topics',
        )}
        <p className="channel-field-hint">
          Agents may create empty named topics, then rename, close or reopen the topics they
          created. Forum actions require bot administrator permission.
          {authoring?.native_telegram_general_topic_lifecycle_enabled
            ? ' General topics are included; reopening General also makes it visible.'
            : ' General topics are unavailable.'}
        </p>
        <Toggle
          {...field('/message_events', 'Receive message edits and reactions')}
          disabled={
            !authoring?.native_telegram_message_events_enabled && value.message_events !== true
          }
          onChange={(enabled) =>
            onChange(
              enabled
                ? { ...value, message_events: true }
                : without(value, ['message_events', 'channel_posts', 'member_join_chat_ids']),
            )
          }
          hint="Reaction updates require bot administrator access. Anonymous reactions and aggregate reaction counts keep the actor unknown and require open sender admission. Telegram does not provide general message deletion events."
        />
        <Toggle
          {...field('/channel_posts', 'Receive channel posts and edits')}
          disabled={
            value.message_events !== true ||
            (!authoring?.native_telegram_message_events_enabled && value.channel_posts !== true)
          }
          onChange={(enabled) => onChange(optional(value, 'channel_posts', enabled || undefined))}
          hint="Requires message events and open sender admission. Existing webhooks may need registration refreshed."
        />
        <TelegramMemberJoinFields value={value} onChange={onChange} />
      </AdvancedFields>
    </>
  );
}

export function DiscordSourceFields({ value, onChange }: EditorFields) {
  const discovery = useRelayCapabilities();
  const unavailable = nativeDiscordUnavailable(discovery);
  const field = bind({ value, onChange });
  const intents = typeof value.intents === 'number' ? value.intents : 37377;
  const guilds = Boolean(intents & 512);
  const direct = Boolean(intents & 4096);
  const reactions = Boolean(intents & (1024 | 8192));
  function updateIntent(bits: number, enabled: boolean) {
    let next = ((enabled ? intents | bits : intents & ~bits) | 32768) & ~(1024 | 8192);
    if (reactions) next |= (next & 512 ? 1024 : 0) | (next & 4096 ? 8192 : 0);
    onChange({ ...value, intents: next });
  }
  const flags = nativeFlags(field, discovery.authoring);
  return (
    <Section title="Direct Discord bot">
      <TextField
        {...field('/bot_id', 'Discord bot user ID')}
        validationMessage={botIdMessage(value.bot_id, 'discord')}
        required
      />
      <p className="channel-field-hint">
        {unavailable ??
          'Install your bot in the intended server and enable Message Content Intent.'}
      </p>
      <AdvancedFields title="Discord message and thread rules">
        <Toggle
          label="Receive server messages"
          value={guilds}
          disabled={guilds && !direct}
          onChange={(enabled) => updateIntent(513, enabled)}
        />
        <Toggle
          label="Receive direct messages"
          value={direct}
          disabled={direct && !guilds}
          onChange={(enabled) => updateIntent(4096, enabled)}
        />
        {(discovery.authoring?.native_discord_reactions_enabled || reactions) && (
          <Toggle
            label="Receive reactions to retained messages"
            value={reactions}
            onChange={(enabled) =>
              onChange({
                ...value,
                intents: enabled
                  ? intents | (guilds ? 1024 : 0) | (direct ? 8192 : 0)
                  : intents & ~(1024 | 8192),
              })
            }
          />
        )}
        {flags(
          'native_discord_thread_lifecycle_enabled',
          'thread_lifecycle',
          'Manage threads from incoming messages',
          true,
        )}
        {flags(
          'native_discord_conversation_history_enabled',
          'conversation_history',
          'Read earlier conversation messages',
          true,
        )}
        {flags(
          'native_discord_thread_history_enabled',
          'thread_history',
          'Read earlier thread messages',
          true,
        )}
      </AdvancedFields>
    </Section>
  );
}

const identityFields = [
  ['app_id', 'App ID'],
  ['tenant_key', 'Tenant key'],
  ['bot_open_id', 'Bot open ID'],
] as const;

export function NativeLarkSourceFields({ value, onChange }: EditorFields) {
  const discovery = useRelayCapabilities();
  const unavailable = nativeLarkUnavailable(discovery, false);
  const field = bind({ value, onChange });
  const identity = object(value.identity);
  return (
    <Section title="App and resources">
      <Choice
        {...field('/identity/region', 'App region')}
        options={[
          { value: 'lark', label: 'Lark (international)' },
          { value: 'feishu', label: 'Feishu (China)' },
        ]}
      />
      {identityFields.map(([key, label]) => (
        <TextField
          key={key}
          {...field(`/identity/${key}`, label)}
          validationMessage={larkIdentityMessage(identity[key], key)}
          required
        />
      ))}
      <Toggle
        {...field('/separate_app', 'This is a separate app with its own webhook')}
        hint="Lark and Feishu allow one request URL per app. Use the new channel webhook in this app after saving."
      />
      <p className="channel-field-hint">
        {discovery.authoring?.native_lark_controls_enabled
          ? 'Enable interactive replies in the app’s Callback configuration and subscribe to card.action.trigger only. This subscription is separate from message events.'
          : 'Interactive card, button and choice replies are disabled on this gateway.'}{' '}
        {discovery.authoring?.native_lark_forms_enabled
          ? 'Form submissions are enabled for the original person in the same conversation or group thread.'
          : 'Form replies are disabled.'}
      </p>
      {(discovery.authoring?.native_lark_conversation_history_enabled ||
        value.conversation_history === true) && (
        <Toggle
          {...field('/conversation_history', 'Allow original conversation history')}
          onChange={(enabled) =>
            onChange(optional(value, 'conversation_history', enabled || undefined))
          }
          hint="Requires the app’s message read permissions. Thread reads may need several empty scan pages."
        />
      )}
      {unavailable && (
        <p className="channel-field-hint">{unavailable} Saved settings are retained.</p>
      )}
    </Section>
  );
}

const whatsappIdentity = [
  ['app_id', 'Meta app ID'],
  ['waba_id', 'WhatsApp Business account ID'],
  ['phone_number_id', 'Phone number ID'],
] as const;

export function WhatsappSourceFields({ value, onChange }: EditorFields) {
  const discovery = useRelayCapabilities();
  const { authoring } = discovery;
  const unavailable = nativeWhatsappUnavailable(discovery, false);
  const field = bind({ value, onChange });
  const groups = strings(value.group_ids);
  const groupsEnabled = authoring?.native_whatsapp_groups_writes_enabled === true;
  const formsEnabled =
    authoring?.native_whatsapp_forms_enabled && authoring.native_whatsapp_flow_writes_enabled;
  return (
    <Section title="WhatsApp Business account">
      {whatsappIdentity.map(([key, label]) => (
        <TextField key={key} {...field(`/${key}`, label)} required />
      ))}
      <p className="channel-field-hint">
        {unavailable ??
          'Use a dedicated Meta app. Configure its webhook URL and verification token after saving.'}
      </p>
      <AdvancedFields title="WhatsApp groups, message changes and forms">
        {(groupsEnabled || groups.length > 0) && (
          <StringList
            {...field('/group_ids', 'Allowed group IDs')}
            value={groups}
            max={groupsEnabled ? 16 : groups.length}
            onChange={(ids) => onChange(optional(value, 'group_ids', ids.length ? ids : undefined))}
          />
        )}
        {(groupsEnabled || groups.length > 0) && (
          <p className="channel-field-hint">
            Use group IDs provided for this Official Business Account phone.
          </p>
        )}
        <Toggle
          {...field('/message_events', 'Allow coexistence incoming edits and deletions')}
          disabled={
            !authoring?.native_whatsapp_message_events_enabled && value.message_events !== true
          }
          hint="Business App coexistence accounts can receive edits and deletions for private messages retained after activation."
        />
        <Toggle
          {...field('/forms_enabled', 'Allow managed WhatsApp forms')}
          disabled={!formsEnabled && value.forms_enabled !== true}
          hint="Forms require separate preparation and an explicit reply within the service window."
        />
      </AdvancedFields>
    </Section>
  );
}
