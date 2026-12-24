import type { DocumentView } from '../api/documents';
import { routePath } from '../routing/routes';
import { Button } from '../ui/Button';
import { IconListPenOutline16 } from '../ui/icons';

export function DocumentGallery({
  items,
  loading,
  viewer,
  deletionAvailable,
  onOpen,
  onDelete,
}: {
  readonly items: readonly DocumentView[];
  readonly loading: boolean;
  readonly viewer: string;
  readonly deletionAvailable: boolean;
  readonly onOpen: (documentId: string) => void;
  readonly onDelete: (document: DocumentView) => void;
}) {
  return (
    <div className="document-gallery" aria-busy={loading}>
      {items.map((document) => (
        <div className="document-gallery__item" key={document.id}>
          <a
            className="document-card"
            href={routePath({ kind: 'document', documentId: document.id })}
            onClick={(event) => {
              if (event.button || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey)
                return;
              event.preventDefault();
              onOpen(document.id);
            }}
          >
            <div className="document-card__preview" aria-hidden="true">
              <IconListPenOutline16 size={24} />
              <span>{document.title}</span>
            </div>
            <div className="document-card__info">
              <strong>{document.title}</strong>
              <small>
                {document.access === 'owner' ? 'Your document' : 'Shared with you'} · Updated{' '}
                {new Date(document.updated_at).toLocaleDateString()}
              </small>
            </div>
          </a>
          {deletionAvailable ? (
            <div className="document-gallery__actions">
              {document.access === 'owner' && document.owner_subject === viewer ? (
                <Button
                  variant="danger"
                  size="sm"
                  aria-label={`Delete ${document.title}`}
                  onClick={() => onDelete(document)}
                >
                  Delete
                </Button>
              ) : null}
            </div>
          ) : null}
        </div>
      ))}
    </div>
  );
}
