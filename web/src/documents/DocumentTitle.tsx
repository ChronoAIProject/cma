import { useId, type Ref } from 'react';
import { handleDocumentSaveShortcut } from './documentSaveShortcut';

export function documentTitleError(title: string): string | undefined {
  const trimmed = title.trim();
  if (!trimmed) return 'Enter a document title.';
  if (new TextEncoder().encode(trimmed).length > 240)
    return 'Keep the document title within 240 bytes.';
}

export function DocumentTitle({
  ref,
  title,
  owner,
  editable,
  reading,
  saving,
  onChange,
  onSave,
}: {
  readonly ref: Ref<HTMLInputElement>;
  readonly title: string;
  readonly owner: boolean;
  readonly editable: boolean;
  readonly reading: boolean;
  readonly saving: boolean;
  readonly onChange: (title: string) => void;
  readonly onSave: () => void;
}) {
  const errorId = useId();
  const error = owner ? documentTitleError(title) : undefined;
  return (
    <div className="document-page__title-field">
      {reading ? (
        <h1 className="document-title document-page__title">{title}</h1>
      ) : (
        <>
          <h1 className="sr-only">{title}</h1>
          <input
            ref={ref}
            className="document-title document-page__title"
            aria-label="Document title"
            aria-invalid={error ? true : undefined}
            aria-describedby={error ? errorId : undefined}
            value={title}
            maxLength={240}
            disabled={!editable}
            readOnly={saving}
            onChange={(event) => onChange(event.target.value)}
            onKeyDown={(event) => handleDocumentSaveShortcut(event, onSave)}
          />
        </>
      )}
      {error ? (
        <p className="document-page__title-error" id={errorId} role="alert">
          {error}
        </p>
      ) : null}
    </div>
  );
}
