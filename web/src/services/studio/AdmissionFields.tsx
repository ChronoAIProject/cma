import { useRelayCapabilities } from '../RelayCapabilities';
import { missingLarkAllowedSender } from './contracts/fields';
import { Choice, Section, StringList } from './FieldControls';
import { object, strings, type Fields } from '../channelForm/model';
import { useId, useState } from 'react';
import { ProtocolError, AdmissionPolicySchema } from '@cma/client';
import { Button } from '../../ui/Button';
import { bind } from './StudioFields';

const triggerScopeDescription =
  'These rules control who can trigger the agent. Quoted messages, threads, and authorized history can still include messages from senders outside the allowlist.';

function IdentityFields({
  path,
  label,
  value,
  onChange,
}: {
  path: string;
  label: string;
  value: unknown;
  onChange: (v: Fields) => void;
}) {
  const current = object(value);
  return (
    <Section title={label} path={current.type === 'allowlist' ? undefined : path}>
      <Choice
        path={`${path}/type`}
        label={`${label} policy`}
        value={current.type}
        options={['deny', 'open', 'allowlist']}
        onChange={(type) => onChange(type === 'allowlist' ? { type, ids: [] } : { type })}
      />
      {current.type === 'allowlist' ? (
        <StringList
          path={path}
          label={`${label} IDs`}
          value={strings(current.ids)}
          onChange={(ids) => onChange({ ...current, ids })}
        />
      ) : null}
    </Section>
  );
}
export function AdmissionFields({
  path = 'admission',
  value,
  onChange,
  label = 'Admission',
  allowBotMessages = true,
  privateChats = false,
  allowReplyToBot = true,
  allowGroupMentions = true,
  requireAllowedSender = false,
  restrictNewScope = true,
}: {
  path?: string;
  value: unknown;
  onChange: (v: Fields) => void;
  label?: string;
  allowBotMessages?: boolean;
  privateChats?: boolean;
  allowReplyToBot?: boolean;
  allowGroupMentions?: boolean;
  requireAllowedSender?: boolean;
  restrictNewScope?: boolean;
}) {
  const { authoring } = useRelayCapabilities();
  const admission = object(value);
  const field = bind({ value: admission, onChange }, path);
  const allowedSenders = strings(admission.sender_ids);
  const senderList = object(admission.senders);
  const groupOptions = ['deny', 'all'];
  if (allowGroupMentions) groupOptions.push('mention');
  if (allowGroupMentions && allowReplyToBot)
    groupOptions.push('reply_to_bot', 'mention_or_reply_to_bot');
  function changePolicy(type: string) {
    if (type === 'scoped') {
      const senders =
        admission.type === 'allowlist' || restrictNewScope
          ? { type: 'allowlist', ids: allowedSenders }
          : { type: 'open' };
      const groups = restrictNewScope || privateChats ? 'deny' : groupOptions.at(-1);
      onChange({
        type,
        senders,
        chats: { type: 'open' },
        groups: groups === 'all' ? 'deny' : groups,
      });
    } else {
      const sender_ids = senderList.type === 'allowlist' ? strings(senderList.ids) : [];
      onChange(type === 'allowlist' ? { type, sender_ids } : { type });
    }
  }
  return (
    <Section
      title={label}
      description={triggerScopeDescription}
      path={admission.type === 'allowlist' ? undefined : path}
    >
      <Choice
        {...field('/type', `${label} policy`)}
        options={[
          { value: 'all', label: 'All messages' },
          { value: 'allowlist', label: 'Allowed senders' },
          {
            value: 'scoped',
            label: privateChats ? 'Sender and chat rules' : 'Sender, chat and group rules',
          },
        ]}
        onChange={changePolicy}
      />
      {admission.type === 'allowlist' && (
        <StringList
          {...field('/sender_ids', 'Allowed sender IDs')}
          path={path}
          value={allowedSenders}
          validationMessage={
            requireAllowedSender && allowedSenders.every((sender) => !sender.trim())
              ? missingLarkAllowedSender
              : undefined
          }
        />
      )}
      {admission.type === 'scoped' && (
        <>
          {(['senders', 'chats'] as const).map((key) => (
            <IdentityFields
              key={key}
              {...field('/' + key, key === 'senders' ? 'Senders' : 'Chats')}
            />
          ))}
          {!privateChats && (
            <Choice {...field('/groups', 'Group messages')} options={groupOptions} />
          )}
          {allowBotMessages && (
            <Choice
              {...field('/bot_messages', 'Messages from bots', 'deny')}
              options={[
                { value: 'deny', label: 'Ignore bots' },
                {
                  value: 'native_mentions',
                  label: 'Verified mentions only',
                  unavailable:
                    authoring?.native_bot_mentions_writes_enabled === false
                      ? 'New native bot mention writes are disabled on this gateway.'
                      : undefined,
                },
              ]}
            />
          )}
        </>
      )}
    </Section>
  );
}

export function isMessageSource(type: unknown): boolean {
  return ['nyxid_relay', 'telegram', 'discord', 'native_lark', 'whatsapp'].some(
    (kind) => kind === type,
  );
}

export function SourceAdmissionFields({
  value,
  onChange,
  restrictNewScope,
}: {
  value: Fields;
  onChange: (value: Fields) => void;
  restrictNewScope?: boolean;
}) {
  if (!isMessageSource(value.type)) return null;
  const whatsapp = value.type === 'whatsapp';
  return (
    <AdmissionFields
      value={value.admission}
      restrictNewScope={restrictNewScope}
      onChange={(admission) => onChange({ ...value, admission })}
      allowBotMessages={!['discord', 'native_lark', 'whatsapp'].includes(String(value.type))}
      allowReplyToBot={value.type !== 'native_lark' && !whatsapp}
      privateChats={whatsapp && strings(value.group_ids).length === 0}
      allowGroupMentions={!whatsapp}
      requireAllowedSender={value.type === 'native_lark'}
    />
  );
}

function savedPolicy(admission: unknown) {
  try {
    return AdmissionPolicySchema(admission);
  } catch (error) {
    if (!(error instanceof ProtocolError)) throw error;
  }
}

const groupLabels = {
  all: 'Any eligible group message',
  deny: 'No group messages',
  mention: 'Mention the bot',
  reply_to_bot: 'Reply to the bot',
  mention_or_reply_to_bot: 'Mention or reply to the bot',
};

export function AdmissionSummary({
  admission,
  version,
  connected,
}: {
  admission: unknown;
  version: number;
  connected: boolean;
}) {
  const heading = useId();
  const details = useId();
  const [reveal, setReveal] = useState(false);
  const policy = savedPolicy(admission);
  const scoped = policy?.type === 'scoped' ? policy : undefined;
  const senders =
    policy?.type === 'allowlist'
      ? { type: 'allowlist' as const, ids: policy.sender_ids }
      : scoped?.senders;
  const rules = [
    ['Senders', 'sender', senders],
    ['Conversations', 'conversation', scoped?.chats],
  ] as const;
  const lists = rules.flatMap(([, , rule]) => (rule?.type === 'allowlist' ? [rule.ids] : []));
  const hasIds = lists.some((ids) => ids.length > 0);
  return (
    <section aria-labelledby={heading} className="channel-inspector__section">
      <h3 id={heading}>Who can trigger</h3>
      <p className="channel-field-hint">
        Saved channel version {version}. Live enforcement has not been verified here.
      </p>
      <p className="channel-field-hint">{triggerScopeDescription}</p>
      {connected && (
        <p className="channel-field-hint">
          The connection manages the bot identity and credentials. Trigger rules are saved in this
          channel.
        </p>
      )}
      {policy ? (
        <>
          {policy.type === 'all' && <p>All eligible senders and conversations.</p>}
          {lists.length === 2 && (
            <p>Both the sender and the conversation must match. The group rule still applies.</p>
          )}
          {lists.some((ids) => ids.length === 0) && (
            <p>An empty allowlist blocks all triggers for this source.</p>
          )}
          <dl id={details} className="channel-inspector__facts">
            {rules.map(
              ([label, noun, rule]) =>
                rule && (
                  <div key={label}>
                    <dt>{label}</dt>
                    <dd>
                      {rule.type === 'open' ? (
                        'No restriction'
                      ) : rule.type === 'deny' ? (
                        'None allowed'
                      ) : !rule.ids.length ? (
                        'Empty allowlist'
                      ) : (
                        <>
                          {rule.ids.length} {noun} {rule.ids.length === 1 ? 'ID' : 'IDs'}
                          <ul className="channel-inspector__ids">
                            {rule.ids.map((id, index) => (
                              <li key={index}>
                                {reveal
                                  ? id
                                  : '••••' +
                                    (Array.from(id).length > 8
                                      ? Array.from(id).slice(-4).join('')
                                      : '')}
                              </li>
                            ))}
                          </ul>
                        </>
                      )}
                    </dd>
                  </div>
                ),
            )}
            <div>
              <dt>Group rule</dt>
              <dd>{groupLabels[scoped?.groups ?? 'all']}</dd>
            </div>
            <div>
              <dt>Messages from bots</dt>
              <dd>
                {scoped?.bot_messages === 'native_mentions'
                  ? 'Verified mentions in groups only. Sender and conversation rules still apply.'
                  : 'Ignored'}
              </dd>
            </div>
          </dl>
          {hasIds && (
            <>
              <p className="channel-field-hint">
                Saved IDs are retained. Display names are unverified.
              </p>
              <Button
                variant="outline"
                size="sm"
                aria-controls={details}
                onClick={() => setReveal(!reveal)}
              >
                {reveal ? 'Hide full IDs' : 'Show full IDs'}
              </Button>
            </>
          )}
        </>
      ) : (
        <p className="channel-field-hint">Saved trigger rules are unavailable for this source.</p>
      )}
    </section>
  );
}
