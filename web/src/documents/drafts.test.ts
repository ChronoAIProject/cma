import { expect, it } from 'vitest';
import { documentDraft, retainDocumentDraft, type DocumentDraft } from './drafts';

it('keeps the latest 20 drafts in memory with separate owner and document keys', () => {
  const draft: DocumentDraft = {
    title: 'Example',
    markdown: 'Unsaved text',
    sourceRevision: 3,
    saveIntent: {
      key: 'example-save',
      body: { title: 'Example', markdown: 'Unsaved text', expected_revision: 3 },
    },
  };
  for (let index = 0; index < 20; index += 1) {
    retainDocumentDraft('owner-a', `doc-${index}`, draft);
  }
  retainDocumentDraft('owner-a', 'doc-0', draft);
  retainDocumentDraft('owner-b', 'doc-0', { ...draft, sourceRevision: 4 });

  expect(documentDraft('owner-a', 'doc-1')).toBeUndefined();
  expect(documentDraft('owner-a', 'doc-0')).toEqual(draft);
  expect(documentDraft('owner-b', 'doc-0')?.sourceRevision).toBe(4);
  retainDocumentDraft('owner-b', 'doc-0');
  expect(documentDraft('owner-b', 'doc-0')).toBeUndefined();
  expect(documentDraft('owner-a', 'doc-0')).toEqual(draft);
});
