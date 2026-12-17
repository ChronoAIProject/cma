import { AsyncStatus } from '../ui/AsyncStatus';
import { focusTarget } from '../ui/focus';
import { useImperativeHandle, useState, type RefObject } from 'react';
import { Button } from '../ui/Button';
import { Modal } from '../ui/Modal';

export interface ComposerSuggestionEditorHandle {
  edit(text: string, onEdited?: (edited: boolean) => void): void;
  restore(text: string, onRestored: () => void): void;
  discardUndo(): void;
}

export function ComposerSuggestionEditor({
  editorRef,
  inputRef,
  content,
  onChange,
  hasAttachments = false,
  restoreDisabled = false,
}: {
  readonly editorRef?: RefObject<ComposerSuggestionEditorHandle | null>;
  readonly inputRef: RefObject<HTMLTextAreaElement | null>;
  readonly content: string;
  readonly onChange: (content: string) => void;
  readonly hasAttachments?: boolean;
  readonly restoreDisabled?: boolean;
}) {
  const [confirmation, setConfirmation] = useState<{
    text: string;
    restoring?: boolean;
    onEdited?: (edited: boolean) => void;
  }>();
  const [replacement, setReplacement] = useState<{
    before: string;
    after: string;
    onEdited?: (edited: boolean) => void;
  }>();
  if (restoreDisabled && confirmation?.restoring) setConfirmation(undefined);
  function applyOrConfirm(text: string, restoring: boolean, onEdited?: (edited: boolean) => void) {
    focusTarget(inputRef.current, { preventScroll: true });
    if (content !== '' || (restoring && hasAttachments)) {
      setConfirmation({ text, restoring, onEdited });
      return;
    }
    setReplacement(undefined);
    onChange(text);
    onEdited?.(true);
  }
  useImperativeHandle(editorRef, () => ({
    discardUndo: () => setReplacement(undefined),
    edit(text, onEdited) {
      applyOrConfirm(text, false, onEdited);
    },
    restore(text, onRestored) {
      if (!restoreDisabled) applyOrConfirm(text, true, () => onRestored());
    },
  }));
  const cancel = () => setConfirmation(undefined);
  return (
    <>
      {replacement && content === replacement.after && (
        <p className="agent-composer__notice">
          <AsyncStatus as="span" kind="complete" message="Draft text replaced." />{' '}
          <Button
            size="sm"
            onClick={() => {
              onChange(replacement.before);
              replacement.onEdited?.(false);
              setReplacement(undefined);
              focusTarget(inputRef.current, { preventScroll: true });
            }}
          >
            Undo replacement
          </Button>
        </p>
      )}
      <Modal
        open={confirmation !== undefined}
        title="Keep your draft?"
        onClose={cancel}
        description={
          confirmation?.restoring
            ? 'Add this message to your current draft? Your text and attachments will be kept. Nothing will be sent.'
            : 'Choose how to add the suggestion. Your attachments stay in the composer.'
        }
        footer={
          <>
            {!confirmation?.restoring ? <Button onClick={cancel}>Cancel</Button> : null}
            {!confirmation?.restoring ? (
              <Button
                onClick={() => {
                  if (confirmation === undefined) return;
                  setReplacement({
                    before: content,
                    after: confirmation.text,
                    onEdited: confirmation.onEdited,
                  });
                  onChange(confirmation.text);
                  confirmation.onEdited?.(true);
                  setConfirmation(undefined);
                }}
              >
                Replace text
              </Button>
            ) : null}
            <Button
              onClick={() => {
                if (confirmation === undefined) return;
                onChange(
                  `${content}${confirmation.restoring && content === '' ? '' : '\n'}${confirmation.text}`,
                );
                setReplacement(undefined);
                confirmation.onEdited?.(true);
                setConfirmation(undefined);
              }}
            >
              {confirmation?.restoring ? 'Add to current draft' : 'Append to draft'}
            </Button>
            {confirmation?.restoring ? (
              <Button onClick={cancel} variant="primary" data-initial-focus="true">
                Keep editing
              </Button>
            ) : null}
          </>
        }
      />
    </>
  );
}
