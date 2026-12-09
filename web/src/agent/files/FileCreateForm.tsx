import { useId, useRef, type Ref, type RefObject } from 'react';
import { focusTarget } from '../../ui/focus';
import { Input } from '../../ui/Input';
import { Button } from '../../ui/Button';

export function fileNameIssue(name: string): string | undefined {
  if (
    !name.trim() ||
    /[/\\]/.test(name) ||
    [...name].some((character) => character.charCodeAt(0) < 32) ||
    name === '.' ||
    name === '..'
  )
    return 'Enter a file or folder name without path separators.';
  if (new TextEncoder().encode(name).byteLength > 255)
    return 'File and folder names must be at most 255 UTF-8 bytes.';
}

export function FileCreateForm({
  ref,
  kind,
  inputRef,
  renameFrom,
  name,
  busy,
  onName,
  onCancel,
  onCreate,
}: {
  readonly ref?: Ref<HTMLFormElement>;
  readonly kind: 'file' | 'directory';
  readonly inputRef?: RefObject<HTMLInputElement | null>;
  readonly renameFrom?: string;
  readonly name: string;
  readonly busy: boolean;
  readonly onName: (name: string) => void;
  readonly onCancel: () => void;
  readonly onCreate: () => void;
}) {
  const renaming = renameFrom !== undefined;
  const label = renaming ? 'New file name' : kind === 'directory' ? 'Folder name' : 'File name';
  const errorId = useId();
  const localInput = useRef<HTMLInputElement>(null);
  const input = inputRef ?? localInput;
  const issue =
    fileNameIssue(name) ??
    (renaming && /[\u007f-\u009f]/u.test(name)
      ? 'Enter a name without control characters.'
      : undefined);
  const unchanged = renaming && name === renameFrom;
  return (
    <form
      ref={ref}
      className="agent-files__create"
      onKeyDown={(event) => {
        if (renaming && event.key === 'Escape' && !busy) {
          event.preventDefault();
          event.stopPropagation();
          onCancel();
        }
      }}
      onSubmit={(event) => {
        event.preventDefault();
        if (busy || unchanged) return;
        focusTarget(input.current);
        if (!issue) onCreate();
      }}
    >
      <label>
        {label}
        <Input
          ref={input}
          autoFocus
          aria-label={label}
          aria-invalid={issue ? true : undefined}
          aria-describedby={issue ? errorId : undefined}
          value={name}
          readOnly={busy}
          onChange={(event) => onName(event.target.value)}
        />
      </label>
      {issue ? <p id={errorId}>{issue}</p> : null}
      <Button size="sm" disabled={busy} onClick={onCancel}>
        Cancel
      </Button>
      <Button size="sm" variant="primary" type="submit" disabled={busy || !!issue || unchanged}>
        {renaming ? 'Rename' : 'Create'}
      </Button>
    </form>
  );
}
