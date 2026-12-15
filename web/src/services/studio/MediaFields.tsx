import { useRef } from 'react';
import { Button } from '../../ui/Button';
import { useFocusRecovery } from '../../ui/focus/useFocusRecovery';
import { usePresenceExiting } from '../../ui/Presence';
import { Choice, Section, TextField } from './FieldControls';
import {
  maxOutboundMedia,
  outboundMediaKinds,
  type OutboundAttachmentErrors,
  type OutboundMediaDraft,
  type OutboundMediaKind,
  type OutboundNativeAttachment,
} from '../outboundMedia';

export function MediaFields({
  items,
  errors,
  onChange,
}: {
  readonly items: readonly OutboundMediaDraft[];
  readonly errors: readonly OutboundAttachmentErrors[];
  readonly onChange: (items: OutboundMediaDraft[]) => void;
}) {
  const addButton = useRef<HTMLButtonElement>(null);
  const rootRef = useRef<HTMLFieldSetElement>(null);
  const exiting = usePresenceExiting();
  const { itemRef } = useFocusRecovery({
    rootRef,
    keys: items.map(({ id }) => id),
    fallbackRef: addButton,
    active: !exiting,
  });
  const update = (id: string, patch: Partial<OutboundMediaDraft>) =>
    onChange(items.map((item) => (item.id === id ? { ...item, ...patch } : item)));

  return (
    <Section title="Media attachments" focusRootRef={rootRef}>
      <p className="channel-field-hint">
        Add up to four public HTTPS media URLs. Message text is optional when media is attached.
      </p>
      {items.map((item, index) => (
        <Section
          key={item.id}
          title={`Attachment ${index + 1}`}
          aria-label={`Attachment ${index + 1}`}
          focusItemRef={itemRef(item.id)}
        >
          <div className="channel-form-grid">
            <Choice
              label={`Media type ${index + 1}`}
              value={item.kind}
              options={outboundMediaKinds.map((kind) => ({
                value: kind,
                label: kind.charAt(0).toUpperCase() + kind.slice(1),
              }))}
              onChange={(kind) => update(item.id, { kind: kind as OutboundMediaKind })}
            />
            <TextField
              label={`HTTPS URL ${index + 1}`}
              value={item.url}
              required
              validationMessage={errors[index]?.url}
              onChange={(url) => update(item.id, { url })}
            />
            <TextField
              label={`Filename ${index + 1} (optional)`}
              value={item.filename}
              validationMessage={errors[index]?.filename}
              onChange={(filename) => update(item.id, { filename })}
            />
            <TextField
              label={`MIME type ${index + 1} (optional)`}
              value={item.mime}
              validationMessage={errors[index]?.mime}
              onChange={(mime) => update(item.id, { mime })}
            />
          </div>
          <TextField
            label={`Caption ${index + 1} (optional)`}
            value={item.caption}
            validationMessage={errors[index]?.caption}
            onChange={(caption) => update(item.id, { caption })}
          />
          <Button
            variant="danger"
            size="sm"
            aria-label={`Remove attachment ${index + 1}`}
            onClick={() => onChange(items.filter((row) => row.id !== item.id))}
          >
            Remove attachment
          </Button>
        </Section>
      ))}
      <Button
        variant="outline"
        size="sm"
        ref={addButton}
        disabled={items.length >= maxOutboundMedia}
        onClick={() =>
          onChange([
            ...items,
            {
              id: crypto.randomUUID(),
              kind: 'image',
              url: '',
              filename: '',
              mime: '',
              caption: '',
            },
          ])
        }
      >
        Add media attachment
      </Button>
    </Section>
  );
}

/** Review text only: remote content is never fetched by opening the inspector. */
export function MediaReview({ items }: { readonly items: readonly OutboundNativeAttachment[] }) {
  return items.length ? (
    <Section title={`Media attachments (${items.length})`}>
      {items.map((item, index) => (
        <div className="channel-value-field" key={index}>
          <p>
            <strong>
              {index + 1}. {item.kind}
            </strong>
            {item.filename ? ` · ${item.filename}` : ''}
          </p>
          <p>{item.source.url}</p>
          {item.mime_type ? (
            <p className="channel-field-hint">MIME type: {item.mime_type}</p>
          ) : null}
          {item.caption ? <p>Caption: {item.caption}</p> : null}
        </div>
      ))}
    </Section>
  ) : null;
}
