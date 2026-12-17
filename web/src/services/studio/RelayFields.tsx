import { useCallback, useState, type ReactNode } from 'react';
import type { cmaeg } from '@cma/client';
import { readResourceConnections } from '../../data/services/channels/studio';
import { Button } from '../../ui/Button';
import { Choice, Section, StringList, TextField, Toggle } from './FieldControls';
import { object, strings, text, without } from '../channelForm/model';
import { modeUnavailable, RelayDiscoveryNotice, useRelayCapabilities } from '../RelayCapabilities';
import { useStudioRead } from './StudioDiscovery';
import { TelegramMemberJoinFields } from './NativeChatFields';
import { AdvancedFields, bind, type EditorFields } from './StudioFields';

const connectionError: Record<number, string> = {
  401: 'Sign in again to load your connections. Your entered binding is retained.',
  403: 'Your current access does not allow connection discovery. You can keep an existing binding.',
  404: 'Connection selection is not available on this gateway yet. You can enter the existing IDs manually.',
};
const retainBinding = () => {};

export function LarkConnectionSelector({
  platform,
  connectionId,
  catalogId,
  onSelect,
  children,
}: {
  platform: cmaeg.ResourcePlatform;
  connectionId: string;
  catalogId: string;
  onSelect: (connection: cmaeg.ResourceConnection) => void;
  children: ReactNode;
}) {
  const [started, start] = useState(false);
  const [manual, setManual] = useState(Boolean(connectionId || catalogId));
  const load = useCallback(
    (signal: AbortSignal) => readResourceConnections(platform, signal),
    [platform],
  );
  const { read: list, retry } = useStudioRead(started, load, retainBinding);
  const loading = list.status === 'loading';
  const items = list.status === 'ready' ? list.value : [];
  const message =
    list.status === 'failed' || list.status === 'denied'
      ? (connectionError[list.code ?? 0] ??
        'Connections could not be loaded. Retry or enter the existing IDs manually.')
      : undefined;
  const selected = items.find(
    (item) => item.user_service_id === connectionId && item.catalog_service_id === catalogId,
  );
  return (
    <>
      <Button
        variant="outline"
        size="sm"
        aria-disabled={loading || undefined}
        onClick={loading ? undefined : started ? retry : () => start(true)}
      >
        {message
          ? 'Retry connections'
          : list.status === 'ready'
            ? 'Refresh connections'
            : 'Load my bot connections'}
      </Button>
      {loading && <p role="status">Loading your existing connections…</p>}
      {message && (
        <p className="channel-field-hint" role="status">
          {message}
        </p>
      )}
      {items.length > 0 && (
        <Choice
          label="Existing bot API connection"
          value={selected?.user_service_id ?? ''}
          options={items.map((item) => ({
            value: item.user_service_id,
            label: `${item.name} · ${item.source === 'organization' ? 'Organization' : 'Personal'} · ${item.user_service_id}`,
          }))}
          onChange={(id) => {
            const connection = items.find((item) => item.user_service_id === id);
            if (connection) {
              onSelect(connection);
              setManual(false);
            }
          }}
        />
      )}
      {list.status === 'ready' && !items.length && (
        <p role="status">
          No eligible {platform === 'feishu' ? 'Feishu' : 'Lark'} bot connections were found.
        </p>
      )}
      {list.status === 'ready' && connectionId && !selected && (
        <p>Your current binding is retained even though it is not in this connection list.</p>
      )}
      <p className="channel-field-hint">
        Choosing a connection does not grant access to the channel key or confirm the receiving app
        and bot.
      </p>
      <Toggle label="Enter connection IDs manually" value={manual} onChange={setManual} />
      {manual && children}
    </>
  );
}

function LarkBinding({ value, onChange, effects }: EditorFields & { effects?: boolean }) {
  const { authoring } = useRelayCapabilities();
  const field = bind({ value, onChange });
  const path = effects ? '/lark_message_effects' : '/lark_resources';
  const bindingPath = effects ? `${path}/connection` : path;
  const allowed = effects
    ? authoring?.lark_message_effects_writes_enabled
    : authoring?.lark_resource_writes_enabled;
  const setting = field(path, effects ? 'Allow message effects' : 'Read media in rich-text posts');
  const binding = field(bindingPath, '');
  const connection = object(binding.value);
  const enabled = setting.value != null;
  if (!enabled && !allowed) return null;
  const platform = value.platform === 'feishu' ? 'feishu' : 'lark';
  const identifiers = (
    <>
      <TextField
        {...field(
          `${bindingPath}/user_service_id`,
          effects ? 'Message effects connection ID' : 'NyxID service connection ID',
        )}
        required
      />
      <TextField
        {...field(
          `${bindingPath}/catalog_service_id`,
          effects ? 'Message effects catalog service ID' : 'NyxID catalog service ID',
        )}
        required
      />
    </>
  );
  return (
    <AdvancedFields title={effects ? 'Manage the bot’s sent messages' : 'App and resources'}>
      <Toggle
        {...setting}
        value={enabled}
        onChange={(active) => {
          const empty = { user_service_id: '', catalog_service_id: '', app_id: '' };
          setting.onChange(
            active
              ? effects
                ? { connection: empty, delete: true, reaction: true }
                : empty
              : undefined,
          );
        }}
      />
      {enabled && (
        <fieldset className="channel-form-section" disabled={!allowed}>
          {effects ? (
            <>
              <Toggle {...field(`${path}/delete`, 'Delete sent messages')} />
              <Toggle {...field(`${path}/reaction`, 'Add, replace and clear the bot’s reaction')} />
            </>
          ) : (
            <p className="channel-field-hint">
              Enter the independently confirmed open_id for the receiving bot.
            </p>
          )}
          {allowed ? (
            <LarkConnectionSelector
              key={platform}
              platform={platform}
              connectionId={text(connection.user_service_id)}
              catalogId={text(connection.catalog_service_id)}
              onSelect={({ user_service_id, catalog_service_id }) =>
                binding.onChange({ ...connection, user_service_id, catalog_service_id })
              }
            >
              {identifiers}
            </LarkConnectionSelector>
          ) : (
            identifiers
          )}
          <TextField
            {...field(
              `${bindingPath}/app_id`,
              effects ? 'Message effects app ID' : 'Receiving app ID',
            )}
            required
          />
          {!allowed && (
            <p className="channel-field-hint">
              The gateway retains this binding. You can remove it.
            </p>
          )}
        </fieldset>
      )}
    </AdvancedFields>
  );
}

export function LarkResourceFields(props: EditorFields) {
  return <LarkBinding {...props} />;
}

export function LarkMessageEffectsFields(props: EditorFields) {
  return <LarkBinding {...props} effects />;
}

export function RelayFields({ value, onChange }: EditorFields) {
  const discovery = useRelayCapabilities();
  const field = bind({ value, onChange });
  const platform = text(value.platform);
  const rawUnavailable = modeUnavailable(discovery, platform, 'raw_event');
  const trustedUnavailable = modeUnavailable(discovery, platform, 'trusted_normalized');
  return (
    <>
      <Section title="NyxID connection" focusTarget="relay-routes">
        <p className="channel-field-hint">
          Copy the issuer, signing key ID, and route IDs from a NyxID connection you own.
        </p>
        <TextField {...field('/issuer', 'NyxID issuer')} required />
        <TextField {...field('/key_id', 'Signing key ID')} required />
        <StringList
          {...field('/route_ids', 'Route IDs')}
          value={strings(value.route_ids)}
          requiredItems
        />
        <TextField {...field('/bot_id', 'Bot ID')} />
        <TextField {...field('/bot_username', 'Bot username')} />
        <RelayDiscoveryNotice />
      </Section>
      {['discord', 'whatsapp', 'slack'].includes(platform) && (
        <AdvancedFields title="Incoming message verification" enabled={false}>
          {platform === 'slack' ? (
            <Toggle
              {...field('/trust_normalized', 'Trust normalized NyxID messages')}
              disabled={Boolean(trustedUnavailable) && value.trust_normalized !== true}
            />
          ) : (
            <Choice
              label="Incoming message verification"
              value={value.verify_raw_event ? 'verified' : value.trust_normalized ? 'trusted' : ''}
              options={[
                {
                  value: '',
                  label: 'Choose verification',
                  unavailable: 'Select an explicit policy.',
                },
                {
                  value: 'verified',
                  label: 'Verify original platform event',
                  unavailable: rawUnavailable,
                },
                {
                  value: 'trusted',
                  label: 'Trust normalized NyxID messages',
                  unavailable: trustedUnavailable,
                },
              ]}
              onChange={(mode) =>
                onChange({
                  ...without(value, ['trust_normalized', 'verify_raw_event']),
                  ...(mode === 'verified'
                    ? { verify_raw_event: true }
                    : { trust_normalized: true }),
                })
              }
            />
          )}
          {value.verify_raw_event === true && rawUnavailable && (
            <p className="channel-field-hint">
              {rawUnavailable} The saved setting is retained, with no automatic switch to normalized
              trust.
            </p>
          )}
          {value.trust_normalized === true && (
            <p className="channel-field-hint">
              This trusts NyxID’s normalized fields without checking the original event.
            </p>
          )}
        </AdvancedFields>
      )}
      {platform === 'telegram' && (
        <AdvancedFields title="Telegram event rules">
          <TelegramMemberJoinFields value={value} onChange={onChange} />
        </AdvancedFields>
      )}
      {['lark', 'feishu'].includes(platform) && (
        <>
          <LarkResourceFields value={value} onChange={onChange} />
          <LarkMessageEffectsFields value={value} onChange={onChange} />
        </>
      )}
    </>
  );
}
