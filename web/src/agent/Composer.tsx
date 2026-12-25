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
import { attachmentMessage, transferredFiles } from './attachments';
import { useUnsavedDraft } from './draft';
import { useComposerAttachments } from './useComposerAttachments';
import { ComposerAttachmentPicker, ComposerAttachments } from './ComposerAttachments';
import { useComposerCommands } from './ComposerCommands';
import { commandRefusal } from './slashCommands';
import { SteeringModePicker } from './SteeringMode';
import './Composer.css';
import styles from './Composer.module.css';
import timeline from './TurnLayout.module.css';
import { ResponseStop, responseStop } from './ResponseStop';
import { readyStop } from './live';
import { ComposerSuggestionEditor } from './ComposerSuggestionEditor';
import type { ComposerProps } from './ComposerProps';
import { useComposerResize } from './useComposerResize';
import { AccessConversation } from './AgentAccessRequests';

export function Composer(props: ComposerProps) {
  const accessProgress = useContext(AccessConversation)?.progress;
  const {
    rechecking = false,
    editorRef,
    suggestionScope,
    draft,
    availableCommands,
    settings,
    onSteeringModeChange,
    status,
    onRestart,
    pausedNotice,
    running,
    queueWhileRunning,
    stop = readyStop,
    stopShownAtReply = false,
    inputAvailability,
    busy,
    sending = false,
    waiting,
    quickMessages = [],
    uploadAttachment,
    attachmentMedia,
    firstTextSend,
    onSend,
    onFocusHeld,
    onStop,
    onReload,
  } = props;
  const [statusSlot, setStatusSlot] = useState<HTMLDivElement | null>(null);
  const unsaved = useUnsavedDraft();
  const box = draft ?? unsaved;
  const { content, setContent } = box;
  const [commandError, setCommandError] = useState<string>();
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const submitRef = useRef<HTMLButtonElement>(null);
  const composing = useRef(false);
  const [inputFocused, setInputFocused] = useState(false);
  const [inputComposing, setInputComposing] = useState(false);
  function focusInput(reason: 'ready' | 'pressed') {
    // History can finish after the owner has already focused a computer tab.
    if (reason === 'ready' && document.activeElement && document.activeElement !== document.body)
      return;
    focusTarget(inputRef.current, { preventScroll: true });
  }
  const stopControl = responseStop({
    stop,
    running,
    busy,
    locked: rechecking,
    shownAtReply: stopShownAtReply,
  });
  function pressStop() {
    focusInput('pressed');
    void onStop();
  }
  const noticeId = useId();
  const draftStatusId = useId();
  const capability = messageCapability(
    accessProgress
      ? { ...props, inputAvailability: { allowed: false }, firstTextSend: undefined }
      : props,
  );
  const notice = accessProgress ?? inputAvailability.notice ?? pausedNotice;
  const attachments = useComposerAttachments(
    box,
    uploadAttachment,
    !rechecking && capability.attachmentEnabled,
  );
  useComposerResize(inputRef, content);
  const messageContent = attachmentMessage(content, attachments.items);
  const inBox = useRef<string>(undefined);
  const { text: waitingText, notSent, onTextChange } = { ...waiting };
  useLayoutEffect(() => {
    inBox.current = messageContent;
    onTextChange?.();
    return () => {
      inBox.current = undefined;
    };
  }, [messageContent, onTextChange]);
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
    content,
    availableCommands,
    capability.canEditCommands && !rechecking,
    inputRef,
    (value) => {
      editorRef?.current?.discardUndo();
      setCommandError(undefined);
      setContent(value);
    },
  );

  useEffect(() => {
    if (usable) focusInput('ready');
  }, [usable]);

  /** Whether the message is on its way now. */
  const submit = (quickMessage?: string) => {
    const message = quickMessage ?? messageContent;
    const dispatch =
      quickMessage === undefined
        ? action.dispatch
        : ({ kind: capability.canQuickSend ? 'direct' : 'blocked' } as const);
    if (rechecking || message === '' || composing.current || dispatch.kind === 'blocked')
      return false;
    const refusal = commandRefusal(message, availableCommands, attachments.items.length > 0);
    setCommandError(refusal);
    if (refusal) return false;
    const { items } = attachments;
    // A quick message leaves the text in the message box alone.
    const fromBox = quickMessage === undefined;
    const current = () => !fromBox || inBox.current === message;
    const saved = () => {
      if (!fromBox || !current()) return;
      editorRef?.current?.discardUndo();
      const sent = new Set(items.map(({ key }) => key));
      box.setMessage(({ attachments }) => ({
        content: '',
        attachments: attachments.filter(({ key }) => !sent.has(key)),
      }));
    };
    const send = (verified?: ConnectionReport) =>
      void onSend(message, { fromBox, current, saved, verified });
    if (dispatch.kind === 'verify-first-text') dispatch.start(current, send);
    else send();
    return true;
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
          setCommandError(undefined);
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
        <Button size="sm" disabled={rechecking || busy} onClick={() => void onRestart()}>
          Restart Agent
        </Button>
      ) : null}
      <ComposerDraftNotice draft={draft} />
      {firstTextSend?.pending && <FirstTextSendNotice onCancel={firstTextSend.cancel} />}
      <Presence>
        {commandError ? (
          <p className="agent-composer__notice" role="alert">
            {commandError}
          </p>
        ) : null}
      </Presence>
      <ComposerStatusNotice id={noticeId} notice={notice} />
      <ComposerStatusNotice notice={notSent} />
      <form
        className="agent-composer__form"
        aria-label="Message Agent"
        onSubmit={(event) => {
          event.preventDefault();
          // The button is disabled while the message goes out, so the keyboard would lose its place.
          const byKeyboard = submitRef.current?.matches(':focus-visible');
          if (!submit() || !byKeyboard) return;
          focusInput('pressed');
          onFocusHeld?.(true);
        }}
      >
        <label className="sr-only" htmlFor="agent-message">
          Message
        </label>
        <div ref={setStatusSlot} className="agent-composer__status" />
        <ComposerAttachments
          {...attachments}
          attachmentMedia={attachmentMedia}
          items={attachments.items}
          enabled={capability.attachmentEnabled && uploadAttachment !== undefined}
          locked={capability.attachmentsLocked}
        />
        <div className={`agent-composer__box ${timeline.composerBox}`}>
          <textarea
            ref={inputRef}
            className={timeline.composerDraft}
            id="agent-message"
            rows={2}
            value={content}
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
              setCommandError(undefined);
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
              onFocusHeld?.(false);
              commands.onBlur();
            }}
            onFocus={() => {
              setInputFocused(true);
              commands.onFocus();
            }}
            onPointerDown={() => onFocusHeld?.(false)}
            onKeyDown={(event) => {
              // One that repeats can still be the key that has pressed the button.
              if (!event.repeat) onFocusHeld?.(false);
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
                pressStop();
                return;
              }
              if (event.key === 'Enter' && !event.shiftKey) {
                event.preventDefault();
                if (!event.repeat) submit();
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
                  ref={submitRef}
                  placement="agent-composer__submit"
                  variant="primary"
                  type="submit"
                  icon={<IconSendOutline16 />}
                  waiting={waitingText !== undefined}
                  aria-label={action.sendLabel}
                  title={action.sendLabel}
                  aria-busy={sending}
                  disabled={rechecking || action.dispatch.kind === 'blocked'}
                  aria-describedby={messageDescription}
                />
              ) : (
                <ResponseStop
                  statusSlot={statusSlot}
                  control={stopControl}
                  shortcut={
                    stopControl.enabled && inputFocused && !inputComposing && !commands.open
                  }
                  onStop={pressStop}
                  onReload={onReload}
                />
              )}
            </div>
          </div>
        </div>
      </form>
    </div>
  );
}
