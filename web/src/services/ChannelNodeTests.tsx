import { useChannelWriteGuard } from './useChannelWriteGuard';
import { useRef, useState } from 'react';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { Presence } from '../ui/Presence';
import { segment, ServiceError, serviceRequest, type Denied } from './client';
import { partitionRefusal } from './partitionRecovery';
import { selectionKey, type ChannelSelection } from './channelTopology';

type ProducerResult = {
  readonly kind: 'producer';
  readonly text: string;
  readonly uncertain?: boolean;
  readonly checks?: readonly Check[];
  readonly requestedVersion?: number;
};
type ConsumerResult = {
  readonly kind: 'consumer';
  readonly text: string;
  readonly uncertain?: boolean;
  readonly completed?: boolean;
  readonly providerText?: string;
  readonly acceptedAfterMs?: number;
  readonly requestedVersion?: number;
};
interface Check {
  id: string;
  label: string;
  status: 'passed' | 'unavailable';
  detail: string;
}
export function ChannelNodeTests({
  channelId,
  writable = true,
  channelVersion,
  selection,
  denied,
}: {
  readonly channelId: string;
  readonly writable?: boolean;
  readonly channelVersion?: number;
  readonly selection: ChannelSelection;
  readonly denied: Denied;
}) {
  const canWrite = useChannelWriteGuard(writable);
  const scopeKey = `${channelId}:${selectionKey(selection)}`;
  const [producerResults, setProducerResults] = useState<Record<string, ProducerResult>>({});
  const [consumerResults, setConsumerResults] = useState<Record<string, ConsumerResult>>({});
  const [pending, setPending] = useState<ReadonlySet<string>>(new Set());
  const running = useRef(new Set<string>());
  const source = selection.kind === 'producer';
  const consumerTarget = selection.kind === 'consumer' || selection.kind === 'channel';
  const producerResult = source ? producerResults[scopeKey] : undefined;
  const consumerResult = consumerTarget ? consumerResults[scopeKey] : undefined;
  const busy = pending.has(scopeKey);
  async function test() {
    if ((!source && !consumerTarget) || !canWrite() || running.current.has(scopeKey)) return;
    const targetKey = scopeKey;
    const isProducer = source;
    running.current.add(targetKey);
    setPending(new Set(running.current));
    if (isProducer) {
      setProducerResults((values) => ({
        ...values,
        [targetKey]: { kind: 'producer', text: '', requestedVersion: channelVersion },
      }));
    } else {
      setConsumerResults((values) => ({
        ...values,
        [targetKey]: { kind: 'consumer', text: '', requestedVersion: channelVersion },
      }));
    }
    const path =
      `/v1/channels/${segment(channelId)}` +
      (selection.kind === 'producer'
        ? `/sources/${selection.index}/test`
        : selection.kind === 'consumer'
          ? `/consumers/${segment(selection.id)}/test`
          : '/test');
    try {
      const value = await serviceRequest<{
        first_text?: string;
        accepted_after_ms?: number;
        checks?: readonly Check[];
      }>('event-gateway', path, { method: 'POST', signal: AbortSignal.timeout(125_000) });
      if (!isProducer && typeof value?.first_text !== 'string') {
        throw new Error('Invalid channel test response');
      }
      if (isProducer) {
        setProducerResults((values) => ({
          ...values,
          [targetKey]: {
            kind: 'producer',
            requestedVersion: channelVersion,
            text: 'Configuration check completed. External delivery was not tested.',
            checks: value.checks,
          },
        }));
      } else {
        setConsumerResults((values) => ({
          ...values,
          [targetKey]: {
            kind: 'consumer',
            requestedVersion: channelVersion,
            completed: true,
            text: 'Test turn completed',
            providerText: value.first_text?.trim(),
            acceptedAfterMs: value.accepted_after_ms,
          },
        }));
      }
    } catch (error) {
      if (error instanceof ServiceError && [401, 403].includes(error.status)) denied(error.status);
      const uncertain = !(
        error instanceof ServiceError &&
        error.status >= 400 &&
        error.status < 500
      );
      const refusal =
        !isProducer &&
        error instanceof ServiceError &&
        error.status === 503 &&
        error.code === 'provider_unavailable'
          ? partitionRefusal(error.code)
          : undefined;
      const text =
        refusal ??
        (uncertain
          ? 'Test result is unknown. Check channel activity before sending another test.'
          : error.message);
      if (isProducer) {
        setProducerResults((values) => ({
          ...values,
          [targetKey]: {
            kind: 'producer',
            uncertain,
            requestedVersion: channelVersion,
            text,
          },
        }));
      } else {
        setConsumerResults((values) => ({
          ...values,
          [targetKey]: {
            kind: 'consumer',
            uncertain,
            requestedVersion: channelVersion,
            text,
          },
        }));
      }
    } finally {
      running.current.delete(targetKey);
      setPending(new Set(running.current));
    }
  }
  const staleNotice = (requestedVersion?: number) =>
    requestedVersion !== channelVersion ? (
      <p>
        Configuration changed since this test was requested. Run a new test for the current
        settings.
      </p>
    ) : null;
  return (
    <section className="channel-inspector__test" aria-label="Node test">
      <h3>{source ? 'Check this producer' : 'Test delivery to the agent'}</h3>
      <p>
        {source
          ? 'Checks the saved configuration and credential references. To verify incoming delivery, send a message from this platform.'
          : selection.kind === 'consumer'
            ? 'Starts a short test turn with this consumer’s saved settings. It does not send a message to the external platform.'
            : 'Starts a short test turn with the default consumer. It does not test platform ingress or external message delivery.'}
      </p>
      <Button disabled={!writable || busy} onClick={() => void test()}>
        {busy
          ? source
            ? 'Checking configuration…'
            : 'Sending test…'
          : source
            ? 'Check configuration'
            : 'Send test event'}
      </Button>
      <Presence key={scopeKey}>
        {source && producerResult?.text ? (
          <Alert tone={producerResult.uncertain ? 'warning' : 'info'} title="Test result">
            <p>{producerResult.text}</p>
            {staleNotice(producerResult.requestedVersion)}
            {producerResult.checks ? (
              <ul className="channel-inspector__checks">
                {producerResult.checks.map((check) => (
                  <li key={check.id}>
                    <strong>{check.label}</strong>
                    <span>
                      {check.status === 'passed' ? 'Passed' : 'Unavailable'} · {check.detail}
                    </span>
                  </li>
                ))}
              </ul>
            ) : null}
          </Alert>
        ) : !source && consumerResult?.text ? (
          <Alert
            tone={
              consumerResult.uncertain ? 'warning' : consumerResult.completed ? 'success' : 'info'
            }
            title={consumerResult.completed ? consumerResult.text : 'Test result'}
          >
            {consumerResult.completed ? (
              <>
                {typeof consumerResult.acceptedAfterMs === 'number' &&
                Number.isFinite(consumerResult.acceptedAfterMs) &&
                consumerResult.acceptedAfterMs >= 0 ? (
                  <p>Accepted after {consumerResult.acceptedAfterMs} ms.</p>
                ) : null}
                {consumerResult.providerText ? (
                  <>
                    <p>Provider response</p>
                    <p>{consumerResult.providerText}</p>
                  </>
                ) : (
                  <p>The provider returned no text.</p>
                )}
              </>
            ) : (
              <p>{consumerResult.text}</p>
            )}
            {staleNotice(consumerResult.requestedVersion)}
          </Alert>
        ) : null}
      </Presence>
    </section>
  );
}
