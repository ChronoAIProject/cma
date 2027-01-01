import { useState } from 'react';
import { ApiError, type NotificationAudience } from '@cma/client';
import type { OperatorClient } from '../operator/client';
import {
  useNotificationAdminActions,
  useNotificationRecipients,
  type NotificationsClient,
} from '../data/notifications/queries';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { ComboBox } from '../ui/ComboBox';
import { Modal } from '../ui/Modal';
import { Picker } from '../ui/Picker';
import { Textarea } from '../ui/Textarea';
import { notificationCopy } from '../vocabulary/notificationCopy';
import styles from './NotificationsPage.module.css';

type Message = Parameters<NotificationsClient['send']>[0];
type Confirmation = { readonly message: Message; readonly count: number; readonly key: string };

export function NotificationComposer({
  api,
  operator,
}: {
  readonly api: NotificationsClient;
  readonly operator?: OperatorClient;
}) {
  const copy = notificationCopy();
  const [audience, setAudience] = useState<'direct' | 'broadcast'>('direct');
  const [search, setSearch] = useState('');
  const [recipient, setRecipient] = useState<{ subject: string; display_name: string | null }>();
  const [text, setText] = useState('');
  const [linkToSettings, setLinkToSettings] = useState<'no' | 'yes'>('no');
  const [confirmation, setConfirmation] = useState<Confirmation>();
  const [sent, setSent] = useState<string>();
  const [withdraw, setWithdraw] = useState<{ id: string; key: string }>();
  const [outcome, setOutcome] = useState<{ tone: 'error' | 'success'; message: string }>();
  const [dismissed, setDismissed] = useState(false);
  const find = useNotificationRecipients(
    audience === 'direct' && !recipient ? operator : undefined,
    search.trim(),
  );
  const actions = useNotificationAdminActions(api);
  const busy = actions.preview.isPending || actions.send.isPending || actions.withdraw.isPending;
  const target: NotificationAudience | undefined =
    audience === 'broadcast'
      ? { kind: 'broadcast' }
      : recipient
        ? { kind: 'direct', recipient: recipient.subject }
        : undefined;
  const textError =
    new TextEncoder().encode(text).length > 2048
      ? copy.messageTooLong
      : text.includes('\0')
        ? copy.invalidCharacter
        : undefined;
  const people = find.isSuccess ? (find.data ?? []) : [];

  async function preview() {
    if (!target || !text.trim() || textError) return;
    setOutcome(undefined);
    try {
      const result = await actions.preview.run(target);
      if (result.recipients === 0) {
        setOutcome({ tone: 'error', message: copy.noRecipients });
        return;
      }
      setConfirmation({
        message: {
          preview_id: result.id,
          target,
          text,
          ...(linkToSettings === 'yes' ? { link: { kind: 'platform_settings' } } : {}),
        },
        count: result.recipients,
        key: crypto.randomUUID(),
      });
    } catch {
      setOutcome({ tone: 'error', message: copy.previewFailed });
    }
  }

  async function send() {
    if (!confirmation) return;
    setOutcome(undefined);
    try {
      const result = await actions.send.run(confirmation.message, confirmation.key);
      setSent(result.id);
      setConfirmation(undefined);
      setText('');
      setOutcome({ tone: 'success', message: copy.sent });
    } catch (error) {
      if (error instanceof ApiError && error.code === 'notification_preview_changed') {
        setConfirmation(undefined);
        setOutcome({ tone: 'error', message: copy.audienceChanged });
        return;
      }
      if (
        error instanceof ApiError &&
        error.status >= 400 &&
        error.status < 500 &&
        error.status !== 429
      ) {
        setConfirmation(undefined);
        setOutcome({ tone: 'error', message: copy.sendFailed });
        return;
      }
      setOutcome({
        tone: 'error',
        message: copy.sendUnconfirmed,
      });
    }
  }

  async function withdrawNotice() {
    if (!withdraw) return;
    setOutcome(undefined);
    try {
      await actions.withdraw.run(withdraw.id, withdraw.key);
      setWithdraw(undefined);
      if (sent === withdraw.id) setSent(undefined);
      setOutcome({ tone: 'success', message: copy.withdrawn });
    } catch (error) {
      if (
        error instanceof ApiError &&
        error.status >= 400 &&
        error.status < 500 &&
        error.status !== 429
      ) {
        setWithdraw(undefined);
        setOutcome({ tone: 'error', message: copy.withdrawalFailed });
        return;
      }
      setOutcome({
        tone: 'error',
        message: copy.withdrawalUnconfirmed,
      });
    }
  }

  return (
    <section
      className={styles.form}
      aria-labelledby="notification-compose-heading"
      lang={copy.lang}
    >
      <h2 id="notification-compose-heading">{copy.compose}</h2>
      <Picker
        label={copy.audience}
        value={audience}
        disabled={busy}
        onChange={setAudience}
        options={[
          { value: 'direct', label: copy.direct },
          { value: 'broadcast', label: copy.broadcast },
        ]}
      />
      {audience === 'direct' &&
        (operator ? (
          <ComboBox
            label={copy.recipient}
            listLabel={copy.matchingPeople}
            query={search}
            onQueryChange={(value) => {
              setSearch(value);
              setRecipient(undefined);
              setDismissed(false);
            }}
            onChoose={(id) => {
              const person = people.find((entry) => entry.subject === id);
              if (person) {
                setRecipient(person);
                setSearch(person.display_name?.trim() || copy.selectedPerson);
              }
            }}
            options={people.map((person) => ({
              id: person.subject,
              text: person.display_name?.trim() || copy.nameUnavailable,
              content: person.display_name?.trim() || copy.nameUnavailable,
            }))}
            open={!dismissed && !recipient && people.length > 0}
            onDismiss={() => setDismissed(true)}
            disabled={busy}
            maxLength={128}
            className={styles.form!}
            listClassName={styles.recipientList!}
            inputClassName="input__control"
            field={(input) => (
              <label>
                {copy.findRecipient}
                <span className="input">{input}</span>
              </label>
            )}
            beforeOptions={
              find.isError ? <Alert tone="error">{copy.peopleUnavailable}</Alert> : undefined
            }
          />
        ) : (
          <Alert tone="info">{copy.directoryRequired}</Alert>
        ))}
      <Textarea
        label={copy.message}
        value={text}
        onChange={setText}
        disabled={busy}
        required
        error={textError}
      />
      <Picker
        label={copy.destination}
        value={linkToSettings}
        disabled={busy}
        onChange={setLinkToSettings}
        options={[
          { value: 'no', label: copy.noLink },
          { value: 'yes', label: copy.platformSettings },
        ]}
      />
      <div>
        <Button
          variant="primary"
          disabled={!target || !text.trim() || !!textError || busy}
          onClick={() => void preview()}
        >
          {copy.preview}
        </Button>
      </div>
      {sent && (
        <div>
          <Button
            variant="outline"
            onClick={() => {
              setOutcome(undefined);
              setWithdraw({ id: sent, key: crypto.randomUUID() });
            }}
          >
            {copy.withdrawLast}
          </Button>
        </div>
      )}
      {outcome && !confirmation && !withdraw && (
        <Alert tone={outcome.tone}>{outcome.message}</Alert>
      )}
      <Modal
        open={confirmation !== undefined}
        title={copy.confirm}
        closeLabel={copy.close}
        lang={copy.lang}
        onClose={() => {
          setConfirmation(undefined);
          setOutcome(undefined);
        }}
        dismissible={!busy && outcome?.tone !== 'error'}
        footer={
          <Button variant="primary" disabled={busy} onClick={() => void send()}>
            {outcome?.tone === 'error' ? copy.retrySend : copy.send}
          </Button>
        }
      >
        {confirmation && (
          <>
            <p>{copy.recipientCount(confirmation.count)}</p>
            <p className={styles.message}>{confirmation.message.text}</p>
          </>
        )}
        {outcome?.tone === 'error' && <Alert tone="error">{outcome.message}</Alert>}
      </Modal>
      <Modal
        open={withdraw !== undefined}
        title={copy.withdraw}
        closeLabel={copy.close}
        lang={copy.lang}
        onClose={() => {
          setWithdraw(undefined);
          setOutcome(undefined);
        }}
        dismissible={!busy && outcome?.tone !== 'error'}
        description={copy.withdrawDescription}
        footer={
          <Button variant="danger" disabled={busy} onClick={() => void withdrawNotice()}>
            {outcome?.tone === 'error' ? copy.retryWithdrawal : copy.withdraw}
          </Button>
        }
      >
        {outcome?.tone === 'error' && <Alert tone="error">{outcome.message}</Alert>}
      </Modal>
    </section>
  );
}
