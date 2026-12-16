import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { Alert } from '../../ui/Alert';
import { AsyncStatus } from '../../ui/AsyncStatus';
import { Button } from '../../ui/Button';
import actions from '../ServiceActions.module.css';
import { recoverFocus } from '../../ui/plate';
import { Presence } from '../../ui/Presence';
import sizing from '../../ui/AutosizeTextarea.module.css';
import type { Channel } from '../channelTypes';
import { Choice, TextField, Toggle } from './FieldControls';
import { object, list, text, type ChannelSelection } from '../channelTopology';
import { ServiceError, type Denied } from '../client';
import { outboundPath, requestOutboundReceipt } from '../../data/services/outbound';
import { useRelayCapabilities } from '../RelayCapabilities';
import { useChannelWriteGuard } from '../useChannelWriteGuard';
import { MediaFields, MediaReview } from './MediaFields';
import {
  composeOutboundMessage,
  nativeAttachments,
  outboundAttachmentErrors,
  outboundTextError,
  outboundTextLimit,
  type OutboundMediaDraft,
} from '../outboundMedia';

import { useOutboundJournal, type OutboundIntent } from '../outboundJournal';
import { outboundSeparateMessageEnabled, outboundStatus } from '../outboundStatus';
import { DeliveryReceipt, DeliveryReference, PreviousDeliveryReceipt } from './DeliveryReceipt';

interface Props {
  readonly writable?: boolean;
  readonly owner: string;
  readonly channel: Channel;
  readonly selection: ChannelSelection;
  readonly denied: Denied;
  readonly onAvailability?: (available: boolean) => void;
  readonly onOpenProducer?: (index: number) => void;
  readonly onConfigureRoutes?: () => void;
}
/** Account/channel changes reset visible state without erasing uncertain operations. */
export function SendPanel(props: Props) {
  return <Composer key={JSON.stringify([props.owner, props.channel.record_id])} {...props} />;
}
function Composer({
  owner,
  channel,
  selection,
  denied,
  onAvailability,
  onOpenProducer,
  onConfigureRoutes,
  writable = true,
}: Props) {
  const canWrite = useChannelWriteGuard(writable);
  const capabilities = useRelayCapabilities();
  const journal = useOutboundJournal(owner, channel.record_id);
  const producerIndex =
    selection.kind === 'producer'
      ? selection.index
      : channel.definition.sources.findIndex((value) => {
          const candidate = object(value);
          return (
            candidate.type === 'nyxid_relay' &&
            `relay_${text(candidate.platform)}` === journal.intent?.draft.body.source_id
          );
        });
  const source = object(channel.definition.sources[producerIndex]);
  const selectedRelay = selection.kind === 'producer' && source.type === 'nyxid_relay';
  const sourceId = `relay_${text(source.platform)}`;
  // The channel view also recovers deliveries after their producer is removed.
  const visibleIntent = (intent?: OutboundIntent) =>
    selection.kind === 'channel' || (selectedRelay && intent?.draft.body.source_id === sourceId)
      ? intent
      : undefined;
  const intent = visibleIntent(journal.intent);
  const previous = visibleIntent(journal.previous);
  const { draft, receipt, uncertain = false, preparationExpired = false } = intent ?? {};
  const status = receipt ? outboundStatus(receipt, uncertain, preparationExpired) : undefined;
  const enabled = capabilities.authoring?.outbound_messages_writes_enabled === true;
  const canSeparate = status?.separateMessage && enabled && outboundSeparateMessageEnabled();
  const [acknowledged, setAcknowledged] = useState(false);
  const [message, setMessage] = useState('');
  const [media, setMedia] = useState<OutboundMediaDraft[]>([]);
  const [route, setRoute] = useState<string>();
  const composer = useRef<HTMLFieldSetElement>(null);
  const focusProducer = useRef<number>(undefined);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState('');
  const active = useRef<AbortController | undefined>(undefined);
  const statusElement = useRef<HTMLParagraphElement>(null);
  const fromAction = useRef<{ focus: Element | null; message?: string; read: boolean }>(undefined);
  useLayoutEffect(() => {
    if (pending || !fromAction.current) return;
    const before = fromAction.current;
    fromAction.current = undefined;
    if (
      (before.read || before.message !== status?.message) &&
      (document.activeElement === before.focus || document.activeElement === document.body)
    )
      recoverFocus(statusElement.current);
  }, [pending, status?.message]);
  useEffect(() => () => active.current?.abort(), []);
  const routes = list(source.route_ids).filter(
    (value): value is string => typeof value === 'string' && value.trim().length > 0,
  );
  const selectedRoute =
    route === undefined ? (routes[0] ?? '') : (routes.find((id) => id === route) ?? '');
  // Run after the inspector's selection focus. Hidden or disabled controls
  // cannot receive the one-shot request.
  useEffect(() => {
    const target = focusProducer.current;
    focusProducer.current = undefined;
    if (
      target === undefined ||
      target !== producerIndex ||
      selection.kind !== 'producer' ||
      !writable ||
      draft
    )
      return;
    recoverFocus(
      composer.current?.querySelector<HTMLElement>(selectedRoute ? 'textarea' : 'button'),
    );
  }, [draft, producerIndex, selectedRoute, selection.kind, writable]);
  const base = outboundPath(channel.channel_id);
  const canStart = enabled && selectedRelay && (!journal.intent || Boolean(intent));
  const canCompose = canStart && routes.length > 0;
  const openComposer =
    selection.kind === 'channel' && writable && enabled && routes.length > 0
      ? onOpenProducer
      : undefined;
  const mediaEnabled =
    capabilities.authoring?.native_media_writes_enabled === true &&
    ['telegram', 'lark', 'feishu', 'discord', 'whatsapp'].includes(
      draft ? draft.body.source_id.replace(/^relay_/, '') : text(source.platform),
    );
  const mediaErrors = nativeAttachments(media).map(outboundAttachmentErrors);
  const invalidMedia = mediaErrors.some((errors) => Object.keys(errors).length > 0);
  const hasMedia = (draft?.body.message.native_attachments?.length ?? media.length) > 0;
  const mediaUnavailable = hasMedia && !mediaEnabled;
  const messageError = outboundTextError(message);
  const canReview =
    canCompose &&
    !!selectedRoute &&
    (!!message.trim() || media.length > 0) &&
    !messageError &&
    !invalidMedia &&
    !mediaUnavailable;

  async function act(action: 'prepare' | 'send' | 'read' | 'cancel') {
    if ((action === 'prepare' || action === 'send') && !canWrite()) return;
    if (active.current || (journal.error && action !== 'read')) return;
    if (action === 'send' && (!enabled || mediaUnavailable || !status?.send)) return;
    const request =
      action === 'prepare' ? { action } : receipt && { action, deliveryId: receipt.delivery_id };
    if (!request || (action === 'cancel' && !status?.cancel)) return;
    // A retained preparation recovers its exact existing operation. New writes
    // still require current capabilities; a gate change cannot hide its status.
    if (action === 'prepare' && !draft && !canReview) return;
    const captured = draft ?? {
      key: crypto.randomUUID(),
      body: {
        source_id: sourceId,
        route_id: selectedRoute,
        message: composeOutboundMessage(message, media),
      },
    };
    // Save the exact request and uncertainty before any network effect. A reload
    // can check the same operation; it never invents a replacement key or sends.
    if (
      action !== 'read' &&
      !journal.retain({ ...journal.intent, draft: captured, receipt, uncertain: true })
    )
      return;
    const abort = new AbortController();
    active.current = abort;
    // A send can synchronously remove its focused control when uncertainty is retained.
    if (action === 'send' || action === 'cancel') recoverFocus(statusElement.current);
    fromAction.current = {
      focus: document.activeElement,
      message: status?.message,
      read: action === 'read',
    };
    setPending(true);
    setError('');
    try {
      const value = await requestOutboundReceipt(
        base,
        { ...request, draft: captured },
        abort.signal,
      );
      if (abort.signal.aborted) return;
      journal.retain({
        ...journal.intent,
        draft: captured,
        receipt: value,
        uncertain: value.delivery?.outcome === 'unknown',
      });
    } catch (cause) {
      if (abort.signal.aborted) return;
      if (action === 'read')
        journal.retain({ ...journal.intent, draft: captured, receipt, uncertain: true });
      if (cause instanceof ServiceError && cause.status === 401) denied(cause.status);
      if (
        action === 'send' &&
        cause instanceof ServiceError &&
        cause.status === 410 &&
        cause.message === 'outbound_preparation_expired'
      ) {
        journal.retain({ draft: captured, receipt, uncertain: true, preparationExpired: true });
        return;
      }
      // Only a first, explicitly invalid preparation can be edited immediately.
      // An earlier uncertain request retains its original key even after a 4xx.
      if (
        action === 'prepare' &&
        !draft &&
        cause instanceof ServiceError &&
        [400, 413, 422].includes(cause.status)
      )
        journal.retain();
      setError(
        action === 'send'
          ? 'Sending was not confirmed. Check the saved delivery status; do not send a second copy.'
          : cause instanceof Error
            ? cause.message
            : 'The request could not be confirmed.',
      );
    } finally {
      active.current = undefined;
      if (!abort.signal.aborted) setPending(false);
    }
  }
  const available = Boolean(
    intent || previous || canStart || (selection.kind === 'channel' && journal.recoveryError),
  );
  useEffect(() => {
    onAvailability?.(available);
  }, [available, onAvailability]);
  if (!available) return null;
  function resetComposer() {
    setMessage('');
    setMedia([]);
    setError('');
    setAcknowledged(false);
  }
  function startNewMessage() {
    if (!journal.retain()) return;
    resetComposer();
    if (!canWrite() || (!canCompose && !openComposer)) return;
    setRoute(routes.find((id) => id === draft?.body.route_id) ?? '');
    focusProducer.current = producerIndex;
    openComposer?.(producerIndex);
  }
  return (
    <section className="studio-send" aria-label="Send to saved destination">
      <h3>Send a message</h3>
      <p>
        Review the message before sending it through a saved NyxID conversation.
        {routes.length > 0
          ? " Destination not verified. The gateway hasn't confirmed that this destination accepts manual messages."
          : ''}
      </p>
      {!draft && canStart && !routes.length ? (
        <div>
          <p>No saved destinations. Add a NyxID route ID to this producer and save it.</p>
          {onConfigureRoutes ? (
            <Button variant="outline" size="sm" onClick={onConfigureRoutes}>
              Configure routes
            </Button>
          ) : null}
        </div>
      ) : null}
      {!receipt && !draft && canCompose ? (
        <fieldset
          ref={composer}
          disabled={!writable || pending || !!journal.error}
          className="channel-form-section"
        >
          <Choice
            label="Saved destination"
            value={selectedRoute}
            options={routes}
            onChange={setRoute}
          />
          <TextField
            label="Message text"
            hint={outboundTextLimit}
            validationMessage={messageError}
            value={message}
            onChange={setMessage}
            multiline
            textareaClassName={sizing.endInset}
          />
          {mediaEnabled ? (
            <MediaFields items={media} errors={mediaErrors} onChange={setMedia} />
          ) : null}
          {!mediaEnabled && media.length ? <MediaReview items={nativeAttachments(media)} /> : null}
          {invalidMedia && mediaEnabled ? (
            <AsyncStatus as="p" live="polite" className="channel-field-hint">
              Correct the attachment fields before reviewing.
            </AsyncStatus>
          ) : null}
        </fieldset>
      ) : null}
      {draft ? <DeliveryReceipt draft={draft} /> : null}
      {mediaUnavailable ? (
        <AsyncStatus as="p" live="polite" className="channel-field-hint">
          Your attachments are retained. Media sending is currently unavailable on this gateway.
        </AsyncStatus>
      ) : null}
      <Presence>
        {journal.error || error ? <Alert tone="warning">{journal.error ?? error}</Alert> : null}
      </Presence>
      {status ? (
        <p ref={statusElement} role="status" tabIndex={-1}>
          {status.message}
        </p>
      ) : null}
      {canSeparate ? (
        <Toggle
          label="I understand that the previous message may have been sent and another message could duplicate it."
          value={acknowledged}
          onChange={setAcknowledged}
          disabled={pending}
        />
      ) : null}
      <div className={actions.formActions}>
        {!receipt && (draft || canCompose) ? (
          <Button
            variant={draft ? 'outline' : 'primary'}
            size="sm"
            disabled={!writable || pending || !!journal.error || (!draft && !canReview)}
            onClick={() => void act('prepare')}
          >
            {draft ? 'Check saved request' : 'Review message'}
          </Button>
        ) : null}
        {status?.send ? (
          <Button
            variant="primary"
            size="sm"
            disabled={!writable || pending || !!journal.error || !enabled || mediaUnavailable}
            onClick={() => void act('send')}
          >
            Send message
          </Button>
        ) : null}
        {status?.cancel ? (
          <Button
            variant="outline"
            size="sm"
            disabled={pending || !!journal.error}
            onClick={() => void act('cancel')}
          >
            Cancel
          </Button>
        ) : null}
        {status?.check ? (
          <Button
            variant="outline"
            size="sm"
            aria-disabled={pending}
            onClick={() => void act('read')}
          >
            Check delivery status
          </Button>
        ) : null}
        {canSeparate ? (
          <Button
            variant="outline"
            size="sm"
            disabled={pending || !!journal.error || !acknowledged}
            onClick={() => {
              if (acknowledged && journal.archive()) resetComposer();
            }}
          >
            Start a separate message
          </Button>
        ) : null}
        {status?.newMessage ? (
          <Button
            variant="outline"
            size="sm"
            disabled={pending || !!journal.error}
            onClick={startNewMessage}
          >
            {canCompose || openComposer ? 'New message' : 'Dismiss receipt'}
          </Button>
        ) : null}
      </div>
      {receipt ? <DeliveryReference id={receipt.delivery_id} /> : null}
      {journal.recoveryError ? <Alert tone="warning">{journal.recoveryError}</Alert> : null}
      {previous ? (
        <PreviousDeliveryReceipt
          base={base}
          intent={previous}
          retain={journal.retainPrevious}
          denied={denied}
        />
      ) : null}
    </section>
  );
}
