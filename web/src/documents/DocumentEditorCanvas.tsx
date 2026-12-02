import { lazy, Suspense } from 'react';
import { SkeletonRows } from '../ui/Skeleton';

const RichDocumentEditor = lazy(() => import('./RichDocumentEditor'));

export function DocumentEditorCanvas({
  source,
  retained,
  ready,
  editable,
  onChange,
  onSave,
}: {
  readonly source: string;
  readonly retained: boolean;
  readonly ready: boolean;
  readonly editable: boolean;
  readonly onChange: (markdown: string) => void;
  readonly onSave: () => void;
}) {
  return (
    <div className="document-workspace__canvas document-page__canvas">
      {retained && (
        <Suspense fallback={ready && <EditorLoading label="Opening editor" />}>
          <RichDocumentEditor
            source={source}
            hidden={!ready}
            editable={editable}
            onChange={onChange}
            onSave={onSave}
          />
        </Suspense>
      )}
      {!ready && <EditorLoading label="Loading document" />}
    </div>
  );
}

function EditorLoading({ label }: { readonly label: string }) {
  return (
    <div className="document-editor__paper">
      <SkeletonRows rows={6} label={label} />
    </div>
  );
}
