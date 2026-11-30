import { useId, useState } from 'react';
import { ProtocolError } from '../../api-client/errors';
import {
  AdmissionPolicySchema,
  type AdmissionPolicy,
  type IdentityAdmission,
} from '../../api-client/cmaeg/types/channels';
import { Button } from '../../ui/Button';

export const triggerScopeDescription =
  'These rules control who can trigger the agent. Quoted messages, threads, and authorized history can still include messages from senders outside the allowlist.';

type GroupRule = Extract<AdmissionPolicy, { type: 'scoped' }>['groups'];
const groupLabels: Record<GroupRule, string> = {
  all: 'Any eligible group message',
  deny: 'No group messages',
  mention: 'Mention the bot',
  reply_to_bot: 'Reply to the bot',
  mention_or_reply_to_bot: 'Mention or reply to the bot',
};

function maskId(id: string) {
  const characters = Array.from(id);
  return characters.length > 8 ? `••••${characters.slice(-4).join('')}` : '••••';
}

function IdentityRule({
  label,
  noun,
  rule,
  reveal,
}: {
  label: string;
  noun: string;
  rule: IdentityAdmission;
  reveal: boolean;
}) {
  return (
    <div>
      <dt>{label}</dt>
      <dd>
        {rule.type === 'open' ? (
          'No restriction'
        ) : rule.type === 'deny' ? (
          'None allowed'
        ) : rule.ids.length === 0 ? (
          'Empty allowlist'
        ) : (
          <>
            {rule.ids.length} {noun} {rule.ids.length === 1 ? 'ID' : 'IDs'}
            <ul className="channel-inspector__ids">
              {rule.ids.map((id, index) => (
                <li key={index}>{reveal ? id : maskId(id)}</li>
              ))}
            </ul>
          </>
        )}
      </dd>
    </div>
  );
}

function savedPolicy(admission: unknown) {
  try {
    return AdmissionPolicySchema(admission);
  } catch (error) {
    if (error instanceof ProtocolError) return undefined;
    throw error;
  }
}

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
  const scoped = policy?.type === 'scoped';
  const senders =
    policy?.type === 'allowlist'
      ? ({ type: 'allowlist', ids: policy.sender_ids } satisfies IdentityAdmission)
      : scoped
        ? policy.senders
        : undefined;
  const chats = scoped ? policy.chats : undefined;
  const lists = [senders, chats].filter((rule) => rule?.type === 'allowlist');
  const hasIds = lists.some((rule) => rule.ids.length > 0);
  const hasEmptyList = lists.some((rule) => rule.ids.length === 0);
  return (
    <section aria-labelledby={heading} className="channel-inspector__section">
      <h3 id={heading}>Who can trigger</h3>
      <p className="channel-field-hint">
        Saved channel version {version}. Live enforcement has not been verified here.
      </p>
      <p className="channel-field-hint">{triggerScopeDescription}</p>
      {connected ? (
        <p className="channel-field-hint">
          The connection manages the bot identity and credentials. Trigger rules are saved in this
          channel.
        </p>
      ) : null}
      {!policy ? (
        <p className="channel-field-hint">Saved trigger rules are unavailable for this source.</p>
      ) : (
        <>
          {policy.type === 'all' ? <p>All eligible senders and conversations.</p> : null}
          {senders?.type === 'allowlist' && chats?.type === 'allowlist' ? (
            <p>Both the sender and the conversation must match. The group rule still applies.</p>
          ) : null}
          {hasEmptyList ? <p>An empty allowlist blocks all triggers for this source.</p> : null}
          <dl id={details} className="channel-inspector__facts">
            {senders ? (
              <IdentityRule label="Senders" noun="sender" rule={senders} reveal={reveal} />
            ) : null}
            {chats ? (
              <IdentityRule
                label="Conversations"
                noun="conversation"
                rule={chats}
                reveal={reveal}
              />
            ) : null}
            <div>
              <dt>Group rule</dt>
              <dd>{groupLabels[scoped ? policy.groups : 'all']}</dd>
            </div>
            <div>
              <dt>Messages from bots</dt>
              <dd>
                {scoped && policy.bot_messages === 'native_mentions'
                  ? 'Verified mentions in groups only. Sender and conversation rules still apply.'
                  : 'Ignored'}
              </dd>
            </div>
          </dl>
          {hasIds ? (
            <>
              <p className="channel-field-hint">
                Saved IDs are retained. Display names are unverified.
              </p>
              <Button aria-controls={details} onClick={() => setReveal((current) => !current)}>
                {reveal ? 'Hide full IDs' : 'Show full IDs'}
              </Button>
            </>
          ) : null}
        </>
      )}
    </section>
  );
}
