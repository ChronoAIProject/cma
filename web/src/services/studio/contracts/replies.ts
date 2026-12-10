import { addIssue, throwFirst, type RuleIssue } from './issues';
import { hasCustomSource } from '../../channelForm/customExecution';
import { canonical } from './sources';
import { object, records, text, type Fields } from '../../channelForm/model';

export const synchronousReplyUnavailable = 'Synchronous response requires a Custom event producer.';

export const maxAckDelay = 60_000;
export const ackDelayHint =
  'Use 0 to disable acknowledgements, or a whole number from 1 to 60,000 ms (60 seconds).';

export function authoredAckDelay(value: unknown): number {
  if (value === undefined) return 0;
  return typeof value === 'number' ? value : NaN;
}

export function ackDelayMessage(value: unknown, retained?: unknown) {
  if (value === retained && retained !== undefined) return undefined;
  return typeof value === 'number' && Number.isInteger(value) && value >= 0 && value <= maxAckDelay
    ? undefined
    : ackDelayHint;
}
export function supportsVerifiedThreads(value: Fields) {
  const sources = records(value.sources);
  const source = sources[0];
  return (
    sources.length === 1 &&
    source?.type === 'nyxid_relay' &&
    ['lark', 'feishu'].includes(text(source.platform)) &&
    source.trust_normalized !== true &&
    /^ou_[A-Za-z0-9_.-]{1,125}$/.test(text(source.bot_id))
  );
}
export function replyFieldIssues(next: Fields, previous?: Fields) {
  const issues: RuleIssue[] = [];
  const reply = object(next.reply);
  const old = object(previous?.reply);
  const sinks = records(reply.sinks);
  const sync = sinks.findIndex((sink) => sink.type === 'sync');
  if (
    sync !== -1 &&
    !hasCustomSource(next) &&
    (canonical(sinks) !== canonical(old.sinks) ||
      canonical(next.sources) !== canonical(previous?.sources))
  )
    addIssue(issues, `/reply/sinks/${sync}`, synchronousReplyUnavailable);
  const message = ackDelayMessage(authoredAckDelay(reply.ack_after_ms), old.ack_after_ms);
  addIssue(issues, '/reply/ack_after_ms', message);
  if (
    reply.thread_contract != null &&
    !supportsVerifiedThreads(next) &&
    !(
      canonical(reply.thread_contract) === canonical(old.thread_contract) &&
      canonical(next.sources) === canonical(previous?.sources)
    )
  )
    addIssue(
      issues,
      '/reply/thread_contract',
      'Thread following requires one verified NyxID Lark or Feishu producer with a bot ID.',
    );
  return issues;
}

export function validateReplyFields(next: Fields, previous?: Fields) {
  throwFirst(replyFieldIssues(next, previous));
}
