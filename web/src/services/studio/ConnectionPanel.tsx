import { useCallback, useState } from 'react';
import { Choice, Section, TextField, Toggle } from '../channelForm/Fields';
import { ValidationScope } from '../channelForm/ValidationPath';
import {
  customAttachmentDescription,
  customExecutionSelected,
} from '../channelForm/customExecution';
import {
  customUsesHmac,
  object,
  producerCredentialKeys,
  records,
  text,
  without,
  type Fields,
} from '../channelForm/model';
import { readConnections } from '../../data/services/channels/studio';
import {
  modeUnavailable,
  nativeDiscordProviderUnavailable,
  useRelayCapabilities,
} from '../RelayCapabilities';
import type { Denied } from '../client';
import { AdmissionFields, SourceAdmissionFields } from './AdmissionFields';
import { SourceCredentials } from './CredentialFields';
import {
  DiscordSourceFields,
  NativeLarkSourceFields,
  TelegramFields,
  WhatsappSourceFields,
} from './NativeChatFields';
import { RelayFields } from './RelayFields';
import { CustomSourceFields, GitHubFields, useGitHubFacts } from './WebhookFields';
import { useStudioRead } from './StudioDiscovery';
import { bind, type EditorFields } from './StudioFields';
import { channelNameError } from './contracts/fields';
import { fitPartition } from './contracts/grouping';
import {
  nextSource,
  relayPlatformUnavailable,
  relayPlatforms,
  sourceChoices,
} from './contracts/sources';
import { type StudioCapabilities } from './contracts/catalogue';
import { sourceLabel } from './ReviewPanel';

export function ChannelIdentity({
  value,
  onChange,
  saved = false,
}: EditorFields & { saved?: boolean }) {
  const field = bind({ value, onChange });
  const name = text(value.name).trim();
  const bytes = new TextEncoder().encode(name).length;
  const admission = field('/connection_admission', 'Connection admission');
  return (
    <>
      <TextField
        {...field('/name', 'Channel name')}
        required
        hint={`${bytes} / 80 bytes${bytes === 80 ? ' · Byte limit reached.' : ''}`}
        validationMessage={name ? channelNameError(name) : undefined}
      />
      {saved && (
        <Section title="Connection">
          <TextField
            label="Connection reference"
            value={text(value.connection_ref) || 'No shared connection'}
            readOnly
            hint="This channel's saved CMA-managed connection. When empty, the channel uses its producer settings. The reference cannot be added, removed, or replaced after channel creation. To use a different managed connection, create a new channel."
          />
          <Toggle
            {...admission}
            label="Override connection admission"
            value={admission.value != null}
            onChange={(enabled) => admission.onChange(enabled ? { type: 'all' } : undefined)}
          />
          {admission.value != null && <AdmissionFields {...admission} />}
        </Section>
      )}
    </>
  );
}

export function SourceFields({
  value,
  onChange,
  otherSources = [],
  attachmentDescription,
  hideAdmission,
  managedIdentity,
  github,
}: EditorFields & {
  otherSources?: readonly Fields[];
  attachmentDescription?: string;
  hideAdmission?: boolean;
  managedIdentity?: boolean;
  github?: ReturnType<typeof useGitHubFacts>;
}) {
  const discovery = useRelayCapabilities();
  const field = bind({ value, onChange });
  const props = { value, onChange };
  return (
    <>
      {value.type === 'nyxid_relay' && (
        <>
          <Choice
            {...field('/platform', 'Messaging platform')}
            options={[...relayPlatforms.filter((platform) => platform !== 'slack'), 'slack'].map(
              (platform) => ({
                value: platform,
                label: platform,
                unavailable: relayPlatformUnavailable(discovery, otherSources, platform),
              }),
            )}
            onChange={(platform) => {
              const next = {
                ...without(
                  value,
                  platform === value.platform
                    ? []
                    : ['lark_message_effects', 'lark_resources', 'member_join_chat_ids'],
                ),
                platform,
              };
              if (['discord', 'whatsapp'].includes(platform)) {
                if (
                  value.trust_normalized !== true &&
                  !modeUnavailable(discovery, platform, 'raw_event')
                )
                  onChange({ ...next, verify_raw_event: true });
                else onChange(next);
              } else
                onChange(
                  without(
                    next,
                    platform === 'slack'
                      ? ['verify_raw_event']
                      : ['verify_raw_event', 'trust_normalized'],
                  ),
                );
            }}
          />
          <RelayFields {...props} />
        </>
      )}
      {value.type === 'telegram' && <TelegramFields {...props} managedIdentity={managedIdentity} />}
      {value.type === 'whatsapp' && <WhatsappSourceFields {...props} />}
      {value.type === 'native_lark' && <NativeLarkSourceFields {...props} />}
      {value.type === 'discord' && <DiscordSourceFields {...props} />}
      {value.type === 'custom' && (
        <CustomSourceFields {...props} attachmentDescription={attachmentDescription} />
      )}
      {value.type === 'github' && github && <GitHubFields {...props} github={github} />}
      {!hideAdmission && <SourceAdmissionFields {...props} />}
    </>
  );
}

export function useConnectionFacts(
  value: Fields,
  active: boolean,
  denied: Denied,
  managedSetup = true,
) {
  const gateway = useRelayCapabilities();
  const [known, setKnown] = useState<Awaited<ReturnType<typeof readConnections>>['items']>([]);
  const [cursor, setCursor] = useState<string>();
  const load = useCallback((signal: AbortSignal) => readConnections(signal, cursor), [cursor]);
  const connections = useStudioRead(
    active && managedSetup && value.connection_ref != null,
    load,
    denied,
    true,
  );
  const page = connections.read.status === 'ready' ? connections.read.value : undefined;
  const entries = Array.from(
    new Map([...known, ...(page?.items ?? [])].map((row) => [row.connection_ref, row])).values(),
  );
  const githubSource = records(value.sources).find((row) => row.type === 'github');
  const github = useGitHubFacts(active && githubSource != null, githubSource ?? {}, denied);
  const capabilities: StudioCapabilities = {
    gateway,
    managedConnections: entries
      .filter((row) => row.status === 'ready')
      .map((row) => row.connection_ref),
    github:
      github.apps.read.status === 'ready'
        ? { status: 'supported', apps: github.capabilities }
        : { status: github.apps.read.status === 'loading' ? 'loading' : 'unavailable' },
  };
  return {
    connections,
    entries,
    capabilities,
    github,
    more: page?.next_after
      ? () => {
          setKnown(entries);
          setCursor(page.next_after ?? undefined);
        }
      : undefined,
  };
}

export type Facts = ReturnType<typeof useConnectionFacts>;

type SourceRowProps = EditorFields & {
  credentials: EditorFields;
  index: number;
  create?: boolean;
  saved?: boolean;
  savedCustomExecution?: boolean;
  facts: Facts;
};

export function SourceRow({
  value,
  onChange,
  credentials,
  index,
  create,
  saved,
  savedCustomExecution,
  facts,
}: SourceRowProps) {
  const managedIdentity = Boolean(value.connection_ref);
  const rows = records(value.sources);
  const gateway = facts.capabilities.gateway;
  const provider = text(object(value.provider).slug);
  const source = rows[index] ?? (!create && nextSource(gateway, rows, provider));
  if (!source) return <p>This producer is no longer attached. Select another node.</p>;
  const keys = producerCredentialKeys(source).filter(
    (key) => !['hmac_secrets', 'replace_hmac'].includes(key),
  );
  const hmac = customUsesHmac(source);
  const choices = !create && !saved ? sourceChoices(gateway, rows, provider, index) : [];
  const setSource = (next: Fields) => {
    const sources = [...rows];
    sources[index] = next;
    const draft = { ...value, sources };
    onChange(create ? fitPartition(gateway, draft) : draft);
  };
  const providerUnavailable =
    source.type === 'discord' && nativeDiscordProviderUnavailable(gateway, provider);
  return (
    <Section
      title={sourceLabel({ type: text(source.type), platform: text(source.platform) })}
      navigation={false}
    >
      {providerUnavailable && <p className="channel-field-hint">{providerUnavailable}</p>}
      {choices.length > 0 && (
        <Choice
          label={`Producer ${index + 1} connection type`}
          value={source.type}
          options={choices}
          onChange={(type) => {
            const selected = choices.find((option) => option.value === type && !option.unavailable);
            if (selected) setSource(selected.source);
          }}
        />
      )}
      <ValidationScope value={`/sources/${index}`}>
        <SourceFields
          value={source}
          onChange={setSource}
          otherSources={rows.filter((_, i) => index !== i)}
          managedIdentity={managedIdentity}
          attachmentDescription={customAttachmentDescription(
            value,
            create ? customExecutionSelected(gateway, value) : savedCustomExecution === true,
          )}
          github={facts.github}
        />
      </ValidationScope>
      {!managedIdentity && (
        <SourceCredentials {...credentials} keys={keys} create={create} hmac={hmac} />
      )}
    </Section>
  );
}

export { SourceRow as ConnectionPanel };
