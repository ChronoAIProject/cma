import type { RefObject } from 'react';
import { FormField } from '../ui/forms/FormField';
import { fieldState } from '../ui/forms/fieldBinding';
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
  reading,
  editable,
  saving,
  onChange,
  onSave,
}: {
  readonly ref: RefObject<HTMLInputElement | null>;
  readonly title: string;
  readonly reading: boolean;
  readonly editable: boolean;
  readonly saving: boolean;
  readonly onChange: (title: string) => void;
  readonly onSave: () => void;
}) {
  if (reading)
    return <h1 className="document-page__title document-page__reading-title">{title}</h1>;
  return (
    <FormField
      label="Document title"
      labelClassName="sr-only"
      className="document-page__title-field"
      errorClassName="document-page__title-error"
      revision={title}
      state={fieldState(title, documentTitleError(title))}
      announceError
    >
      {(binding) => (
        <input
          {...binding}
          ref={(input) => {
            binding.ref(input);
            ref.current = input;
          }}
          className="document-title document-page__title"
          value={title}
          maxLength={240}
          disabled={!editable}
          readOnly={saving}
          onChange={(event) => onChange(event.target.value)}
          onKeyDown={(event) => handleDocumentSaveShortcut(event, onSave)}
        />
      )}
    </FormField>
  );
}
