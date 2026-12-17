import { focusTarget } from '../ui/focus';
import { Presence } from '../ui/Presence';
import { useConversationFocus } from './environment/useConversationFocus';
import { useContext, useEffect, useId, useLayoutEffect, useRef, useState } from 'react';
import type { ConnectionReport } from '../connections/client';
import { Button } from '../ui/Button';
import { IconSendOutline16 } from '../ui/icons';
import { QuickMessages } from './QuickMessages';
import { ComposerDraftNotice } from './ComposerDraftNotice';
import {
  messageCapability,
  FirstTextSendNotice,
  ComposerStatusNotice,
} from './composerPresentation';
import { attachmentMessage, transferredFiles, type DraftAttachment } from './attachments';
import { useComposerAttachments } from './useComposerAttachments';
import { ComposerAttachmentPicker, ComposerAttachments } from './ComposerAttachments';
import { useComposerCommands } from './ComposerCommands';
import { commandRefusal } from './slashCommands';
import { SteeringModePicker } from './SteeringMode';
import './Composer.css';
import styles from './Composer.module.css';
import timeline from './TurnLayout.module.css';
import { ResponseStop, useResponseStop } from './ResponseStop';
import { ComposerSuggestionEditor } from './ComposerSuggestionEditor';
import type { ComposerProps } from './ComposerProps';
import { useComposerResize } from './useComposerResize';
import { AccessConversation } from './AgentAccessRequests';
import { useUnsavedFormNavigation } from '../ui/forms/useUnsavedFormNavigation';

export function Composer(props: ComposerProps) {
  const accessProgress = useContext(AccessConversation)?.progress;
  const {
    rechecking = false,
    editorRef,
    suggestionScope,
    draft,
    availableCommands,
    settings,
    beforeSend,
    onSteeringModeChange,
    status,
    onRestart,
    pausedNotice,
    running,
    queueWhileRunning,
    controlsUnavailable = false,
    responseControls,
    responseStopState,
    requestPending = false,
    acceptedMessage,
    acceptedSteeringMessage,
    acceptedInterruptionMessage,
    inputAvailability,
    busy,
    quickMessages = [],
    uploadAttachment,
    attachmentMedia,
    firstTextSend,
    onSend,
    onStop,
    stopping = false,
  } = props;
  const { navigationPrompt } = useUnsavedFormNavigation(draft?.unsaved === true, {
    title: 'Leave this draft?',
    description: 'Browser storage could not save this draft. Stay to copy it before leaving.',
    leaveLabel: 'Leave without draft',
  });
  const [statusSlot, setStatusSlot] = useState<HTMLDivElement | null>(null);
  const [localContent, setLocalContent] = useState('');
  const content = draft?.content ?? localContent;
  const setContent = draft?.setContent ?? setLocalContent;
  const previousAccepted = useRef(acceptedMessage);
  const previousSteering = useRef(acceptedSteeringMessage);
  const previousInterruption = useRef(acceptedInterruptionMessage);
  const [submitting, setSubmitting] = useState(false);
  const [commandError, setCommandError] = useState<string>();
  const [handoff, setHandoff] = useState<{ attachments: readonly DraftAttachment[] }>();
  const editVersion = useRef(0);
  const submitted = useRef<{ message: string; version: number; clearsDraft: boolean } | undefined>(
    undefined,
  );
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const sending = useRef(false);
  const composing = useRef(false);
  const [inputFocused, setInputFocused] = useState(false);
  const [inputComposing, setInputComposing] = useState(false);
  function focusInput(reason: 'ready' | 'stop') {
    // History can finish after the owner has already focused a computer tab.
    if (reason === 'ready' && document.activeElement && document.activeElement !== document.body)
      return;
    focusTarget(inputRef.current, { preventScroll: true });
  }
  const stopControl = useResponseStop({
    running,
    availability: responseControls ?? (controlsUnavailable ? 'unbound' : 'available'),
    busy,
    stopping,
    state: responseStopState,
    onStop: () => {
      if (rechecking) return;
      focusInput('stop');
      return onStop();
    },
  });
  const noticeId = useId();
  const draftStatusId = useId();
  const capability = messageCapability(
    accessProgress
      ? { ...props, inputAvailability: { allowed: false }, firstTextSend: undefined }
      : props,
    submitting,
  );
  const notice = accessProgress ?? inputAvailability.notice ?? pausedNotice;
  const attachments = useComposerAttachments(
    draft,
    uploadAttachment,
    !rechecking && capability.attachmentEnabled,
  );
  // Hide the draft during handoff and retain it if sending fails.
  const visibleContent = handoff === undefined ? content : '';
  useComposerResize(inputRef, visibleContent);
  const visibleAttachments =
    handoff === undefined
      ? attachments.items
      : attachments.items.filter(
          (item) => !handoff.attachments.some(({ key }) => key === item.key),
        );
  const messageContent = attachmentMessage(visibleContent, visibleAttachments);
  const action = capability.forMessage({
    message: messageContent,
    hasAttachments: attachments.items.length > 0,
    attachmentsBlocked: attachments.blocked,
  });
  const draftStatusInPlaceholder = queueWhileRunning && stopControl.inProgress;
  const messageDescription =
    [notice === undefined ? undefined : noticeId, action.draftOnly ? draftStatusId : undefined]
      .filter(Boolean)
      .join(' ') || undefined;
  const { steering, usable } = capability;
  const showPicker = steering && onSteeringModeChange !== undefined;
  useConversationFocus(inputRef, capability.canFocus && !rechecking);
  const commands = useComposerCommands(
    visibleContent,
    availableCommands,
    capability.canEditCommands && !rechecking,
    inputRef,
    (value) => {
      editorRef?.current?.discardUndo();
      editVersion.current += 1;
      setCommandError(undefined);
      setContent(value);
    },
  );

  useLayoutEffect(() => {
    const changed = [
      acceptedMessage === previousAccepted.current ? undefined : acceptedMessage,
      acceptedSteeringMessage === previousSteering.current ? undefined : acceptedSteeringMessage,
      acceptedInterruptionMessage === previousInterruption.current
        ? undefined
        : acceptedInterruptionMessage,
    ].filter((value) => value !== undefined);
    previousAccepted.current = acceptedMessage;
    previousSteering.current = acceptedSteeringMessage;
    previousInterruption.current = acceptedInterruptionMessage;
    // A receipt from an earlier visit cannot own text newly typed on this visit.
    if (submitted.current === undefined && editVersion.current !== 0) return;
    if (draft?.beginSubmission) return;
    for (const accepted of changed) {
      if (
        submitted.current !== undefined &&
        submitted.current.message === accepted &&
        (!submitted.current.clearsDraft || submitted.current.version !== editVersion.current)
      )
        continue;
      if (attachmentMessage(content, attachments.items) === accepted) {
        setContent('');
        attachments.accept(attachments.items);
      }
    }
  }, [
    acceptedMessage,
    acceptedSteeringMessage,
    acceptedInterruptionMessage,
    content,
    setContent,
    attachments,
    draft,
  ]);

  useEffect(() => {
    if (usable) focusInput('ready');
  }, [usable]);

  const submit = (quickMessage?: string) => {
    const message = quickMessage ?? messageContent;
    const dispatch =
      quickMessage === undefined
        ? action.dispatch
        : ({ kind: capability.canQuickSend ? 'direct' : 'blocked' } as const);
    if (
      rechecking ||
      message === '' ||
      composing.current ||
      sending.current ||
      dispatch.kind === 'blocked'
    )
      return;
    const refusal = commandRefusal(message, availableCommands, visibleAttachments.length > 0);
    setCommandError(refusal);
    if (refusal) return;
    editorRef?.current?.discardUndo();
    const originalContent = content;
    const submittedAttachments = attachments.items;
    const version = editVersion.current;
    const send = (verified?: ConnectionReport) => {
      const pending = { attachments: submittedAttachments };
      let submission:
        ReturnType<NonNullable<NonNullable<typeof draft>['beginSubmission']>> | undefined;
      sending.current = true;
      setSubmitting(true);
      const finish = () => {
        submission?.settled();
        setHandoff((current) => (current === pending ? undefined : current));
        sending.current = false;
        setSubmitting(false);
      };
      try {
        const accepted = () => {
          if (quickMessage === undefined) {
            if (editVersion.current === version) {
              if (submission) submission.accepted();
              else {
                setContent((current) => (current === originalContent ? '' : current));
                attachments.accept(submittedAttachments);
              }
            }
            setHandoff((current) => (current === pending ? undefined : current));
          }
        };
        const submitMessage = () => {
          if (quickMessage === undefined) {
            submission = draft?.beginSubmission?.(message);
            setHandoff(pending);
          }
          submitted.current = { message, version, clearsDraft: quickMessage === undefined };
          return verified ? onSend(message, accepted, verified) : onSend(message, accepted);
        };
        const sendingRequest = beforeSend
          ? beforeSend().then((saved) => (saved ? submitMessage() : undefined))
          : submitMessage();
        void Promise.resolve(sendingRequest).then(finish, finish);
      } catch {
        // The parent owns delivery errors; never lose a draft to a synchronous refusal.
        finish();
      }
    };
    if (dispatch.kind === 'verify-first-text')
      dispatch.start(
        () => editVersion.current === version && inputRef.current?.value === originalContent,
        send,
      );
    else send();
  };

  return (
    <div
      className={`agent-composer ${timeline.composer}`}
      onPaste={(event) => {
        const files = transferredFiles(event.clipboardData);
        if (files.length === 0) return;
        event.preventDefault();
        if (!rechecking && !capability.attachmentsLocked) attachments.add(files);
      }}
      onDragOver={(event) => {
        if (!Array.from(event.dataTransfer.types).includes('Files')) return;
        event.preventDefault();
        event.dataTransfer.dropEffect =
          !rechecking && capability.attachmentEnabled && !capability.attachmentsLocked
            ? 'copy'
            : 'none';
      }}
      onDrop={(event) => {
        const files = transferredFiles(event.dataTransfer);
        if (files.length === 0) return;
        event.preventDefault();
        if (!rechecking && !capability.attachmentsLocked) attachments.add(files);
      }}
    >
      <ComposerSuggestionEditor
        key={suggestionScope}
        editorRef={editorRef}
        inputRef={inputRef}
        content={content}
        hasAttachments={attachments.items.length > 0}
        restoreDisabled={rechecking || capability.restoreDisabled}
        onChange={(text) => {
          firstTextSend?.cancel();
          editVersion.current += 1;
          setCommandError(undefined);
          setHandoff(undefined);
          setContent(text);
        }}
      />
      <QuickMessages
        messages={quickMessages}
        disabled={rechecking || !capability.canQuickSend}
        onSend={submit}
      />
      {commands.panel}
      {status === 'stopped' && onRestart ? (
        <Button
          size="sm"
          disabled={rechecking || busy || requestPending}
          onClick={() => void onRestart()}
        >
          Restart Agent
        </Button>
      ) : null}
      <ComposerDraftNotice draft={draft} />
      {navigationPrompt}
      {firstTextSend?.pending && <FirstTextSendNotice onCancel={firstTextSend.cancel} />}
      <Presence>
        {commandError ? (
          <p className="agent-composer__notice" role="alert">
            {commandError}
          </p>
        ) : null}
      </Presence>
      <ComposerStatusNotice id={noticeId} notice={notice} />
      <form
        className="agent-composer__form"
        aria-label="Message Agent"
        onSubmit={(event) => {
          event.preventDefault();
          submit();
        }}
      >
        <label className="sr-only" htmlFor="agent-message">
          Message
        </label>
        <div ref={setStatusSlot} className="agent-composer__status" />
        <ComposerAttachments
          {...attachments}
          attachmentMedia={attachmentMedia}
          items={visibleAttachments}
          enabled={capability.attachmentEnabled && uploadAttachment !== undefined}
          locked={capability.attachmentsLocked}
        />
        <div className={`agent-composer__box ${timeline.composerBox}`}>
          <textarea
            ref={inputRef}
            className={timeline.composerDraft}
            id="agent-message"
            rows={2}
            value={visibleContent}
            disabled={!usable}
            readOnly={rechecking}
            aria-describedby={messageDescription}
            aria-autocomplete="list"
            aria-haspopup="listbox"
            aria-controls={commands.listId}
            aria-activedescendant={commands.activeId}
            placeholder={action.inputPlaceholder}
            onChange={(event) => {
              firstTextSend?.cancel();
              editorRef?.current?.discardUndo();
              editVersion.current += 1;
              setCommandError(undefined);
              if (handoff !== undefined) attachments.accept(handoff.attachments);
              setHandoff(undefined);
              setContent(event.target.value);
            }}
            onCompositionStart={() => {
              composing.current = true;
              setInputComposing(true);
            }}
            onCompositionEnd={() => {
              composing.current = false;
              setInputComposing(false);
            }}
            onBlur={() => {
              composing.current = false;
              setInputComposing(false);
              setInputFocused(false);
              commands.onBlur();
            }}
            onFocus={() => {
              setInputFocused(true);
              commands.onFocus();
            }}
            onKeyDown={(event) => {
              if (rechecking) return;
              // Safari can end composition before the confirming Enter and reports keyCode 229.
              if (
                composing.current ||
                event.nativeEvent.isComposing ||
                event.nativeEvent.keyCode === 229
              )
                return;
              if (commands.onKeyDown(event)) return;
              if (event.key === 'Escape' && stopControl.enabled && !event.defaultPrevented) {
                event.preventDefault();
                stopControl.stop();
                return;
              }
              if (event.key === 'Enter' && !event.shiftKey) {
                event.preventDefault();
                submit();
              }
            }}
          />
          <div
            className={`agent-composer__controls ${styles.controls} ${
              action.draftOnly && !draftStatusInPlaceholder && !action.showSubmit
                ? styles.draftStopControls
                : ''
            }`}
            data-steering={showPicker ? '' : undefined}
          >
            {uploadAttachment === undefined ? null : (
              <span className="agent-composer__attach">
                <ComposerAttachmentPicker
                  add={attachments.add}
                  enabled={capability.attachmentEnabled && uploadAttachment !== undefined}
                  locked={rechecking || capability.attachmentsLocked}
                />
              </span>
            )}
            {settings?.(statusSlot)}
            {showPicker ? (
              <SteeringModePicker
                value={steering}
                onChange={onSteeringModeChange}
                disabled={rechecking}
              />
            ) : null}
            <div className={`agent-composer__actions ${styles.actions}`}>
              {action.draftOnly ? (
                <span
                  className={draftStatusInPlaceholder ? 'sr-only' : styles.draftStatus}
                  id={draftStatusId}
                >
                  Draft only
                </span>
              ) : null}
              {action.showSubmit ? (
                <Button
                  placement="agent-composer__submit"
                  variant="primary"
                  type="submit"
                  icon={<IconSendOutline16 />}
                  aria-label={action.sendLabel}
                  title={action.sendLabel}
                  disabled={rechecking || action.dispatch.kind === 'blocked'}
                  aria-describedby={messageDescription}
                />
              ) : (
                <ResponseStop
                  statusSlot={statusSlot}
                  control={
                    rechecking
                      ? { ...stopControl, enabled: false, onCheckStatus: undefined }
                      : stopControl
                  }
                  shortcut={
                    !rechecking &&
                    stopControl.enabled &&
                    inputFocused &&
                    !inputComposing &&
                    !commands.open
                  }
                />
              )}
            </div>
          </div>
        </div>
      </form>
    </div>
  );
}
