import { useLayoutEffect, useRef } from 'react';
import { Button } from '../../ui/Button';
import { recoverFocus } from '../../ui/plate';
import { Choice, NumberField, Section, StringList, TextField, Toggle } from './FieldControls';
import {
  automaticRepliesRequired,
  hasCustomSource,
  requiresAutomaticReplies,
} from '../channelForm/customExecution';
import { object, records, strings } from '../channelForm/model';
import { useRelayCapabilities } from '../RelayCapabilities';
import {
  ackDelayHint,
  ackDelayMessage,
  authoredAckDelay,
  maxAckDelay,
  supportsVerifiedThreads,
  synchronousReplyUnavailable,
} from './contracts/replies';
import { nextSink, sinkTypeUsedBy } from './contracts/grouping';
import { useHmacReferenceError } from './CredentialFields';
import { bind, rows, type EditorFields } from './StudioFields';

function WebhookDestination({ field, index }: { field: ReturnType<typeof bind>; index: number }) {
  const path = `/reply/sinks/${index}`;
  const error = useHmacReferenceError(`${path}/hmac_key_id`);
  return (
    <>
      <TextField {...field(`${path}/url`, `Destination ${index + 1} URL`)} required />
      <TextField
        {...field(`${path}/hmac_key_id`, `Destination ${index + 1} HMAC key ID`)}
        validationMessage={error}
        hint="Use the exact key ID from your HMAC credentials."
        required
      />
    </>
  );
}

export function ReplyFields({
  value,
  onChange,
  retainedAckDelay,
  requireAutomaticReplies,
}: EditorFields & {
  retainedAckDelay?: unknown;
  requireAutomaticReplies?: boolean;
}) {
  const discovery = useRelayCapabilities();
  const field = bind({ value, onChange });
  const auto = requireAutomaticReplies ?? requiresAutomaticReplies(discovery, value);
  const reply = object(value.reply);
  const delay = authoredAckDelay(reply.ack_after_ms);
  const sinks = rows(reply.sinks, field('/reply/sinks', '').onChange);
  const supportsSync = hasCustomSource(value);
  const thread = field('/reply/thread_contract', 'Enable verified thread following');
  const threadUnavailable =
    discovery.authoring?.thread_contract_writes_enabled === false ||
    !supportsVerifiedThreads(value);
  const removeButtons = useRef<(HTMLButtonElement | null)[]>([]);
  const addButton = useRef<HTMLButtonElement>(null);
  const removed = useRef<number>(undefined);
  useLayoutEffect(() => {
    if (removed.current === undefined) return;
    recoverFocus(removeButtons.current[Math.max(0, removed.current - 1)] ?? addButton.current);
    removed.current = undefined;
  });
  return (
    <>
      <Section title="Replies">
        <Toggle
          {...field('/reply/auto_final', 'Send final answers automatically')}
          disabled={auto && reply.auto_final === true}
          hint={auto ? automaticRepliesRequired : undefined}
        />
        <NumberField
          {...field('/reply/ack_after_ms', 'Acknowledgement delay (ms)')}
          value={delay}
          hint={ackDelayHint}
          validationMessage={ackDelayMessage(delay, retainedAckDelay)}
          max={
            delay === retainedAckDelay && typeof delay === 'number'
              ? Math.max(maxAckDelay, delay)
              : maxAckDelay
          }
        />
        {sinks.items.map((sink, index) => {
          const path = `/reply/sinks/${index}`;
          const types = [
            { value: 'source', label: 'Original conversation' },
            { value: 'result_webhook', label: 'Result webhook' },
            {
              value: 'sync',
              label: 'Synchronous response',
              unavailable: supportsSync ? undefined : synchronousReplyUnavailable,
            },
          ];
          return (
            <Section key={index} title={`Reply destination ${index + 1}`}>
              <Choice
                {...field(`${path}/type`, `Destination ${index + 1} type`)}
                includeValueInName
                path={path}
                options={types.map((option) => {
                  const used = sinkTypeUsedBy(sinks.items, index, option.value);
                  return used
                    ? { ...option, unavailable: `Already used by destination ${used}.` }
                    : option;
                })}
                onChange={(type) =>
                  field(path, '').onChange(
                    type === 'result_webhook' ? { type, url: '', hmac_key_id: '' } : { type },
                  )
                }
              />
              {sink.type === 'result_webhook' && <WebhookDestination field={field} index={index} />}
              <Button
                variant="danger"
                size="sm"
                ref={(element) => {
                  removeButtons.current[index] = element;
                }}
                onClick={() => {
                  removed.current = index;
                  sinks.remove(index);
                }}
              >
                Remove destination {index + 1}
              </Button>
            </Section>
          );
        })}
        <Button
          variant="outline"
          size="sm"
          ref={addButton}
          disabled={sinks.items.length >= 3}
          onClick={() => sinks.add(nextSink(sinks.items, supportsSync))}
        >
          Add reply destination
        </Button>
      </Section>
      {(!records(value.sources).some(({ type }) => type === 'native_lark') ||
        thread.value != null) && (
        <Section path={thread.path} title="Native threads">
          <Toggle
            {...thread}
            value={thread.value != null}
            disabled={threadUnavailable && thread.value == null}
            onChange={(enabled) =>
              thread.onChange(enabled ? { version: 1, follow_chat_ids: [] } : undefined)
            }
            hint="Requires a single verified NyxID Lark or Feishu producer with a bot ID."
          />
          {thread.value != null && (
            <StringList
              {...field('/reply/thread_contract/follow_chat_ids', 'Follow chat IDs')}
              value={strings(object(thread.value).follow_chat_ids)}
              max={256}
            />
          )}
        </Section>
      )}
    </>
  );
}
