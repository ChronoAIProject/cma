import {
  Children,
  createContext,
  isValidElement,
  useContext,
  useEffect,
  useState,
  type ReactNode,
} from 'react';
import { Button } from '../ui/Button';
import { AsyncStatus } from '../ui/AsyncStatus';
import { IconCheckOutline16, IconCopyOutline16 } from '../ui/icons';
import './CodeBlock.css';

/** Whether the reply holding a code block is still streaming, so its code is incomplete. */
export const CodeStreamingContext = createContext(false);

function textOf(node: ReactNode): string {
  if (typeof node === 'string' || typeof node === 'number') return String(node);
  if (Array.isArray(node)) return node.map(textOf).join('');
  if (isValidElement<{ children?: ReactNode }>(node)) return textOf(node.props.children);
  return '';
}

/** The fence's info string as written, or nothing; a language is never inferred (§18.11). */
function languageOf(children: ReactNode): string | undefined {
  const code = Children.toArray(children)[0];
  if (!isValidElement<{ className?: string }>(code)) return undefined;
  return /(?:^|\s)language-(\S+)/.exec(code.props.className ?? '')?.[1];
}

function diffLines(source: string) {
  let oldLine: number | undefined;
  let newLine: number | undefined;
  let oldRemaining = 0;
  let newRemaining = 0;
  return source.split('\n').map((line, index, lines) => {
    const hunk = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/.exec(line);
    let kind: 'hunk' | 'added' | 'removed' | undefined;
    let number: number | undefined;
    if (hunk) {
      oldLine = Number(hunk[1]);
      newLine = Number(hunk[3]);
      oldRemaining = Number(hunk[2] ?? 1);
      newRemaining = Number(hunk[4] ?? 1);
      kind = 'hunk';
    } else if (line.startsWith('+') && newLine !== undefined && newRemaining > 0) {
      newRemaining--;
      number = newLine++;
      kind = 'added';
    } else if (line.startsWith('-') && oldLine !== undefined && oldRemaining > 0) {
      oldRemaining--;
      number = oldLine++;
      kind = 'removed';
    } else if (
      line.startsWith(' ') &&
      oldRemaining > 0 &&
      newRemaining > 0 &&
      oldLine !== undefined &&
      newLine !== undefined
    ) {
      oldRemaining--;
      newRemaining--;
      oldLine++;
      number = newLine++;
    } else if (line !== '\\ No newline at end of file') {
      oldRemaining = 0;
      newRemaining = 0;
    }
    return (
      <span key={index} className="code-block__diff-line" data-kind={kind}>
        <span aria-hidden="true" className="code-block__line-number" data-line={number} />
        {line}
        {index < lines.length - 1 ? '\n' : null}
      </span>
    );
  });
}

/**
 * A fenced code block with its language and a Copy key (§13, §29). Copy writes the code
 * exactly as fenced, and stays unavailable while the reply is still arriving, because
 * half a command pasted into a shell is worse than none.
 */
export function CodeBlock({
  children,
  colorDiff = true,
}: {
  readonly children?: ReactNode;
  readonly colorDiff?: boolean;
}) {
  const streaming = useContext(CodeStreamingContext);
  const [copy, setCopy] = useState<'copied' | 'failed'>();
  const language = languageOf(children);
  const text = textOf(children).replace(/\n$/, '');
  const diff =
    colorDiff && language === 'diff' && /^@@ -\d+(?:,\d+)? \+\d+(?:,\d+)? @@/m.test(text);

  useEffect(() => {
    if (copy !== 'copied') return;
    const timer = window.setTimeout(() => setCopy(undefined), 2000);
    return () => window.clearTimeout(timer);
  }, [copy]);

  return (
    <div className="code-block">
      <div className="code-block__header">
        {language === undefined ? (
          <span />
        ) : (
          <span className="code-block__language">{language}</span>
        )}
        <Button
          size="sm"
          icon={copy === 'copied' ? <IconCheckOutline16 /> : <IconCopyOutline16 />}
          aria-label="Copy code"
          title={
            streaming
              ? 'Available when the reply finishes'
              : copy === 'copied'
                ? 'Copied'
                : 'Copy code'
          }
          disabled={streaming || text === ''}
          onClick={() => {
            void (async () => {
              try {
                if (!navigator.clipboard) throw new Error('Clipboard unavailable.');
                await navigator.clipboard.writeText(text);
                setCopy('copied');
              } catch {
                setCopy('failed');
              }
            })();
          }}
        />
      </div>
      <pre className="code-block__pre">
        {diff ? <code className="language-diff">{diffLines(text)}</code> : children}
      </pre>
      {copy ? (
        <AsyncStatus
          kind={copy === 'failed' ? 'error' : 'complete'}
          className={copy === 'failed' ? 'code-block__copy-status' : 'sr-only'}
          message={
            copy === 'copied' ? 'Code copied' : 'Copy failed. Select and copy the code above.'
          }
        />
      ) : null}
    </div>
  );
}
