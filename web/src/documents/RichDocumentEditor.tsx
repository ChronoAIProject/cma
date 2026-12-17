import { useEffect, useId, useMemo, useRef, useState } from 'react';
import { EditorContent, useEditor, useEditorState, type Editor } from '@tiptap/react';
import type { EditorView } from '@tiptap/pm/view';
import { documentExtensions, safeDocumentImage } from './DocumentExtensions';
import { Button } from '../ui/Button';
import { focusEditor } from '../ui/focus/focusEditor';
import { Menu } from '../ui/Menu';
import { Picker } from '../ui/Picker';
import { Modal } from '../ui/Modal';
import { Input } from '../ui/Input';
import { Alert } from '../ui/Alert';
import { IconPlusOutline16 } from '../ui/icons';
import { DocumentOutline } from './DocumentOutline';
import { documentFontSelection } from './documentFontSelection';
import { handleDocumentSaveShortcut } from './documentSaveShortcut';

function preventEditableLinkNavigation(view: EditorView, event: MouseEvent) {
  if (!view.editable || event.button > 1) return false;
  const link = event.target instanceof Element ? event.target.closest('a[href]') : null;
  if (!link || !view.dom.contains(link)) return false;
  event.preventDefault();
  return true;
}

function uploadImage(file: File, editor: Editor, failure: (message: string) => void) {
  if (!/^image\/(png|jpeg|gif|webp)$/.test(file.type) || file.size > 600 * 1024) {
    failure('Use a PNG, JPEG, GIF or WebP image up to 600 KiB, or insert an image URL.');
    return;
  }
  const reader = new FileReader();
  reader.onload = () => {
    if (
      !editor.isDestroyed &&
      typeof reader.result === 'string' &&
      safeDocumentImage(reader.result)
    )
      focusEditor(editor).setImage({ src: reader.result, alt: file.name }).run();
  };
  reader.onerror = () => failure('The image could not be read. Try again.');
  reader.readAsDataURL(file);
}
export default function RichDocumentEditor({
  source,
  editable,
  onChange,
  onSave,
}: {
  readonly source: string;
  readonly editable: boolean;
  readonly onChange: (markdown: string) => void;
  readonly onSave: () => void;
}) {
  const extensions = useMemo(() => documentExtensions(), []);
  const [insertOpen, setInsertOpen] = useState(false);
  const [imageOpen, setImageOpen] = useState(false);
  const [imageUrl, setImageUrl] = useState('');
  const [imageAlt, setImageAlt] = useState('');
  const [error, setError] = useState<string>();
  const [outlineOpen, setOutlineOpen] = useState(false);
  const imageUrlId = useId();
  const imageSrc = safeDocumentImage(imageUrl.trim());
  const invalidImageUrl = imageUrl.trim() !== '' && !imageSrc;
  const insertTrigger = useRef<HTMLButtonElement>(null);
  const upload = useRef<HTMLInputElement>(null);
  const editorRef = useRef<Editor | null>(null);
  const editor = useEditor({
    extensions,
    content: source,
    contentType: 'markdown',
    editable,
    editorProps: {
      attributes: () => ({
        class: 'document-rich-text',
        role: 'textbox',
        'aria-label': 'Document content',
        'aria-multiline': 'true',
        'aria-readonly': String(!(editorRef.current?.options.editable ?? editable)),
        // The browser can blur a focused editor when saving turns off contenteditable.
        tabindex: (editorRef.current?.options.editable ?? editable) ? '0' : '-1',
      }),
      handleClick: (view, _pos, event) => preventEditableLinkNavigation(view, event),
      handleDOMEvents: {
        click: preventEditableLinkNavigation,
        auxclick: preventEditableLinkNavigation,
      },
      handlePaste: (_view, event) => {
        const files = Array.from(event.clipboardData?.files ?? []).filter((file) =>
          file.type.startsWith('image/'),
        );
        if (!files.length || !editable || !editorRef.current) return false;
        event.preventDefault();
        files.forEach((file) => uploadImage(file, editorRef.current!, setError));
        return true;
      },
      handleDrop: (_view, event) => {
        const files = Array.from(event.dataTransfer?.files ?? []).filter((file) =>
          file.type.startsWith('image/'),
        );
        if (!files.length || !editable || !editorRef.current) return false;
        event.preventDefault();
        files.forEach((file) => uploadImage(file, editorRef.current!, setError));
        return true;
      },
      handleKeyDown: (_view, event) => handleDocumentSaveShortcut(event, onSave),
    },
    onUpdate: ({ editor: current }) => {
      const value = current.getMarkdown();
      setError(undefined);
      onChange(value);
    },
  });
  useEffect(() => {
    editorRef.current = editor;
    return () => {
      editorRef.current = null;
    };
  }, [editor]);
  useEffect(() => {
    editor?.setEditable(editable, false);
  }, [editor, editable]);
  const selected = useEditorState({
    editor,
    selector: (context) => ({
      bold: context.editor?.isActive('bold') ?? false,
      italic: context.editor?.isActive('italic') ?? false,
      underline: context.editor?.isActive('underline') ?? false,
      heading: context.editor?.isActive('heading')
        ? `h${context.editor.getAttributes('heading').level}`
        : 'paragraph',
      font: context.editor ? documentFontSelection(context.editor) : 'sans',
      table: context.editor?.isActive('table') ?? false,
      undo: context.editor?.can().undo() ?? false,
      redo: context.editor?.can().redo() ?? false,
    }),
  });
  const insert = (kind: string) => {
    setInsertOpen(false);
    if (!editor || !editable) return;
    if (kind === 'image') {
      setImageUrl('');
      setImageAlt('');
      setImageOpen(true);
      return;
    }
    const chain = focusEditor(editor);
    switch (kind) {
      case 'table':
        chain.insertTable({ rows: 3, cols: 3, withHeaderRow: true }).run();
        break;
      case 'bullet':
        chain.toggleBulletList().run();
        break;
      case 'ordered':
        chain.toggleOrderedList().run();
        break;
      case 'checklist':
        chain.toggleTaskList().run();
        break;
      case 'code':
        chain.toggleCodeBlock().run();
        break;
      case 'divider':
        chain.setHorizontalRule().run();
        break;
      case 'quote':
        chain.toggleBlockquote().run();
        break;
      case 'date':
        chain
          .insertContent({ type: 'date', attrs: { value: new Date().toLocaleDateString('en-CA') } })
          .run();
        break;
      case 'details':
        chain
          .insertContent({
            type: 'details',
            attrs: { open: true },
            content: [
              { type: 'detailsSummary', content: [{ type: 'text', text: 'Details' }] },
              {
                type: 'detailsContent',
                content: [
                  { type: 'paragraph', content: [{ type: 'text', text: 'Add details here.' }] },
                ],
              },
            ],
          })
          .run();
        break;
      case 'mermaid':
        chain
          .insertContent({
            type: 'codeBlock',
            attrs: { language: 'mermaid' },
            content: [{ type: 'text', text: 'flowchart LR\n  A[Start] --> B[Finish]' }],
          })
          .run();
        break;
      case 'row':
        chain.addRowAfter().run();
        break;
      case 'column':
        chain.addColumnAfter().run();
        break;
      case 'remove-table':
        chain.deleteTable().run();
        break;
    }
  };
  return (
    <div className="document-editor" data-reading={!editable || undefined}>
      <div
        className="document-editor__toolbar"
        role="toolbar"
        aria-label={editable ? 'Document formatting' : 'Document navigation'}
      >
        {editable ? (
          <>
            <Picker
              size="sm"
              label="Paragraph style"
              value={selected?.heading ?? 'paragraph'}
              options={[
                { value: 'paragraph', label: 'Text' },
                { value: 'h1', label: 'Heading 1' },
                { value: 'h2', label: 'Heading 2' },
                { value: 'h3', label: 'Heading 3' },
                { value: 'h4', label: 'Heading 4' },
                { value: 'h5', label: 'Heading 5' },
                { value: 'h6', label: 'Heading 6' },
              ]}
              onChange={(value) =>
                editor &&
                (value === 'paragraph'
                  ? focusEditor(editor).setParagraph().run()
                  : focusEditor(editor)
                      .setHeading({ level: Number(value.slice(1)) as 1 | 2 | 3 | 4 | 5 | 6 })
                      .run())
              }
            />
            <Picker
              size="sm"
              label="Font"
              value={selected?.font ?? 'sans'}
              unknownValueLabel="Mixed"
              options={[
                { value: 'sans', label: 'Sans' },
                { value: 'serif', label: 'Serif' },
                { value: 'mono', label: 'Mono' },
              ]}
              onChange={(value) =>
                editor && focusEditor(editor).setMark('documentFont', { family: value }).run()
              }
            />
            <span className="document-editor__separator" aria-hidden="true" />
            <Button
              size="sm"
              variant="ghost"
              aria-label="Bold"
              aria-pressed={selected?.bold}
              onClick={() => editor && focusEditor(editor).toggleBold().run()}
            >
              <strong>B</strong>
            </Button>
            <Button
              size="sm"
              variant="ghost"
              aria-label="Italic"
              aria-pressed={selected?.italic}
              onClick={() => editor && focusEditor(editor).toggleItalic().run()}
            >
              <em>I</em>
            </Button>
            <Button
              size="sm"
              variant="ghost"
              aria-label="Underline"
              aria-pressed={selected?.underline}
              onClick={() => editor && focusEditor(editor).toggleUnderline().run()}
            >
              <u>U</u>
            </Button>
            <span className="document-editor__separator" aria-hidden="true" />
            <Menu
              open={insertOpen}
              label="Insert content"
              anchor={
                <Button
                  ref={insertTrigger}
                  size="sm"
                  variant="ghost"
                  icon={<IconPlusOutline16 />}
                  aria-label="Insert content"
                  aria-haspopup="menu"
                  aria-expanded={insertOpen}
                  onClick={() => setInsertOpen(!insertOpen)}
                />
              }
              onClose={() => setInsertOpen(false)}
              onSelect={insert}
              items={[
                { id: 'table', label: 'Table' },
                { id: 'image', label: 'Image' },
                { id: 'bullet', label: 'Bullet list' },
                { id: 'ordered', label: 'Numbered list' },
                { id: 'checklist', label: 'Checklist' },
                { id: 'quote', label: 'Quote' },
                { id: 'code', label: 'Code block' },
                { id: 'mermaid', label: 'Mermaid diagram' },
                { id: 'details', label: 'Dropdown section' },
                { id: 'date', label: 'Date' },
                { id: 'divider', label: 'Divider' },
                ...(selected?.table
                  ? [
                      { type: 'separator' as const, id: 'table-actions' },
                      { id: 'row', label: 'Add row' },
                      { id: 'column', label: 'Add column' },
                      { id: 'remove-table', label: 'Delete table', danger: true },
                    ]
                  : []),
              ]}
            />
            <Button
              size="sm"
              variant="ghost"
              aria-disabled={!selected?.undo}
              tabIndex={selected?.undo ? undefined : -1}
              onClick={() => {
                if (selected?.undo) editor?.commands.undo();
              }}
            >
              Undo
            </Button>
            <Button
              size="sm"
              variant="ghost"
              aria-disabled={!selected?.redo}
              tabIndex={selected?.redo ? undefined : -1}
              onClick={() => {
                if (selected?.redo) editor?.commands.redo();
              }}
            >
              Redo
            </Button>
          </>
        ) : (
          <span className="document-editor__reading-label">Reading view</span>
        )}
        <Button
          variant="outline"
          size="sm"
          placement="document-editor__outline-toggle"
          aria-expanded={outlineOpen}
          onClick={() => setOutlineOpen(!outlineOpen)}
        >
          On this page
        </Button>
      </div>
      {error ? (
        <Alert
          tone="error"
          actions={
            <Button variant="outline" size="sm" onClick={() => setError(undefined)}>
              Dismiss
            </Button>
          }
        >
          {error}
        </Alert>
      ) : null}
      <div className="document-editor__reading" data-outline={outlineOpen || undefined}>
        <DocumentOutline editor={editor} open={outlineOpen} />
        <div className="document-editor__paper">
          <EditorContent editor={editor} />
        </div>
      </div>
      <Modal
        open={imageOpen}
        getReturnFocus={() => insertTrigger.current}
        title="Insert image"
        onClose={() => setImageOpen(false)}
        footer={
          <>
            <Button variant="outline" onClick={() => upload.current?.click()}>
              Upload image
            </Button>
            <Button
              variant="primary"
              disabled={!imageSrc}
              onClick={() => {
                if (
                  imageSrc &&
                  editable &&
                  editor?.commands.setImage({ src: imageSrc, alt: imageAlt })
                )
                  setImageOpen(false);
              }}
            >
              Insert image
            </Button>
          </>
        }
      >
        <div className="document-field">
          <label htmlFor={imageUrlId}>Image URL</label>
          <Input
            id={imageUrlId}
            value={imageUrl}
            onChange={(event) => setImageUrl(event.target.value)}
            placeholder="https://…"
            data-initial-focus="true"
            aria-invalid={invalidImageUrl || undefined}
            aria-describedby={invalidImageUrl ? `${imageUrlId}-error` : undefined}
          />
          {invalidImageUrl && (
            <span id={`${imageUrlId}-error`} className="field__error" role="alert">
              Enter a full HTTP or HTTPS URL, or a supported PNG, JPEG, GIF or WebP data URL.
            </span>
          )}
        </div>
        <label className="document-field">
          Description
          <Input value={imageAlt} onChange={(event) => setImageAlt(event.target.value)} />
        </label>
        <p>PNG, JPEG, GIF or WebP up to 600 KiB can also be pasted or dropped into the document.</p>
        <input
          ref={upload}
          type="file"
          hidden
          accept="image/png,image/jpeg,image/gif,image/webp"
          onChange={(event) => {
            const file = event.target.files?.[0];
            if (file && editor) {
              uploadImage(file, editor, setError);
              setImageOpen(false);
            }
            event.target.value = '';
          }}
        />
      </Modal>
    </div>
  );
}
