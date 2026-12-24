import { lazy, Suspense } from 'react';
import { SkeletonRows } from '../ui/Skeleton';

const RichDocumentEditor = lazy(() => import('./RichDocumentEditor'));

export function DocumentCanvas({
  mounted,
  visible,
  version,
  markdown,
  editable,
  onChange,
  onSave,
}: {
  readonly mounted: boolean;
  readonly visible: boolean;
  readonly version: number;
  readonly markdown: string;
  readonly editable: boolean;
  readonly onChange: (markdown: string) => void;
  readonly onSave: () => void;
}) {
  return (
    <div className="document-workspace__canvas document-page__canvas" data-testid="document-canvas">
      {/* A same-account recheck pauses access while preserving the editor and its undo history. */}
      {mounted ? (
        <div hidden={!visible} inert={!visible}>
          <Suspense fallback={<DocumentCanvasLoading label="Opening editor" />}>
            <RichDocumentEditor
              key={version}
              source={markdown}
              editable={editable}
              onChange={onChange}
              onSave={onSave}
            />
          </Suspense>
        </div>
      ) : null}
      {visible ? null : <DocumentCanvasLoading label="Loading document" />}
    </div>
  );
}

function DocumentCanvasLoading({ label }: { readonly label: string }) {
  return (
    <div className="document-editor__paper">
      <SkeletonRows rows={6} label={label} />
    </div>
  );
}
