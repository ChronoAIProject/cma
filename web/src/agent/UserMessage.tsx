import { IconPaperclipOutline16 } from '../ui/icons';
import type { UserMessagePresentation } from './attachments';
import './ComposerAttachments.css';

export function UserMessage({ message }: { readonly message: UserMessagePresentation }) {
  if (message.files === undefined) return <p>{message.text}</p>;
  return (
    <>
      <p>{message.text}</p>
      <ul className="message-attachments" aria-label="Attached files">
        {message.files.map((file, index) => (
          <li key={`${String(index)}:${file.path}`} title={file.path}>
            <IconPaperclipOutline16 />
            <span>{file.name}</span>
            <small>
              {file.size_bytes < 1024
                ? `${String(file.size_bytes)} B`
                : `${(file.size_bytes / 1024).toFixed(0)} KiB`}
            </small>
          </li>
        ))}
      </ul>
    </>
  );
}
