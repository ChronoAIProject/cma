import { downloadFile } from '../ui/downloadFile';

export function downloadDocumentDraft(title: string, markdown: string) {
  const name = Array.from(title, (character) =>
    character.charCodeAt(0) < 32 || '/\\'.includes(character) ? '-' : character,
  )
    .join('')
    .slice(0, 100);
  downloadFile({
    blob: new Blob([markdown], { type: 'text/markdown;charset=utf-8' }),
    filename: `${name || 'document'}.md`,
  });
}
