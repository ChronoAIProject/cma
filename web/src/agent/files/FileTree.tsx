import { AsyncStatus } from '../../ui/AsyncStatus';
import { absoluteFilePath } from './filePath';
import { FileChangeStats } from './FileChangeStats';
import { useId, useState, type Ref } from 'react';
import { Menu } from '../../ui/Menu';
import type { FileChange } from '../fileChanges';
import type { AgentFileEntry } from '../../api/agentFiles';
import {
  IconChevronDownOutline14,
  IconChevronRightOutline14,
  IconCodeOutline16,
  IconFolderClose16,
  IconFolderOpen16,
  IconLinkOutline16,
} from '../../ui/icons';

export function FileTree({
  directories,
  expanded,
  hidden,
  selected,
  selectedRowRef,
  loading,
  disabled = false,
  onDirectory,
  changes,
  rootPath = '',
  onFile,
  restorePreviewOpener,
  onRename,
  renameDisabledReason,
}: {
  readonly changes?: ReadonlyMap<string, FileChange>;
  readonly rootPath?: string;
  readonly directories: ReadonlyMap<string, readonly AgentFileEntry[]>;
  readonly expanded: ReadonlySet<string>;
  readonly hidden: boolean;
  readonly selected?: string;
  readonly selectedRowRef?: Ref<HTMLButtonElement>;
  readonly loading: ReadonlySet<string>;
  readonly disabled?: boolean;
  readonly onDirectory: (path: string) => void;
  readonly onFile: (file: AgentFileEntry, opener: HTMLButtonElement) => void;
  readonly restorePreviewOpener?: (element: HTMLButtonElement | null) => void;
  readonly onRename?: (file: AgentFileEntry, opener: HTMLButtonElement) => void;
  readonly renameDisabledReason?: string;
}) {
  const metadataId = useId();
  const [menu, setMenu] = useState<{ path: string; opener: HTMLButtonElement }>();
  if (menu && (disabled || !onRename)) setMenu(undefined);
  const changedFolders = new Set<string>();
  for (const path of changes?.keys() ?? []) {
    const parts = path.split('/');
    parts.pop();
    while (parts.length) {
      changedFolders.add(parts.join('/'));
      parts.pop();
    }
  }
  const rows = (path: string, level: number) => (
    <ul
      className="agent-files__tree"
      aria-label={level === 0 ? `Files in ${absoluteFilePath(rootPath)}` : undefined}
    >
      {(directories.get(path) ?? [])
        .filter((file) => hidden || !file.hidden)
        .map((file) => {
          const absolute = absoluteFilePath(file.path);
          const change = file.kind === 'file' ? changes?.get(file.path) : undefined;
          const descriptionId = `${metadataId}-${encodeURIComponent(file.path)}`;
          const folder = file.kind === 'directory';
          const open = expanded.has(file.path);
          const renamable = file.kind === 'file' && !!onRename && absolute !== undefined;
          const row = (
            <button
              type="button"
              ref={selected === file.path ? selectedRowRef : restorePreviewOpener}
              data-file-preview-opener={`tree:${file.path}`}
              className="agent-files__row"
              aria-expanded={folder ? open : undefined}
              aria-current={selected === file.path ? 'true' : undefined}
              title={absolute}
              aria-label={file.name}
              aria-describedby={
                change || changedFolders.has(file.path)
                  ? `${descriptionId} ${descriptionId}-changes`
                  : descriptionId
              }
              onClick={(event) =>
                folder ? onDirectory(file.path) : onFile(file, event.currentTarget)
              }
              aria-haspopup={renamable ? 'menu' : undefined}
              aria-keyshortcuts={renamable ? 'F2 Shift+F10' : undefined}
              onContextMenu={(event) => {
                if (!renamable || disabled) return;
                event.preventDefault();
                setMenu({ path: file.path, opener: event.currentTarget });
              }}
              onKeyDown={(event) => {
                if (!renamable || disabled) return;
                if (
                  event.key === 'F2' &&
                  !event.altKey &&
                  !event.ctrlKey &&
                  !event.metaKey &&
                  !event.shiftKey
                ) {
                  event.preventDefault();
                  if (!renameDisabledReason) onRename?.(file, event.currentTarget);
                } else if (event.key === 'ContextMenu' || (event.shiftKey && event.key === 'F10')) {
                  event.preventDefault();
                  setMenu({ path: file.path, opener: event.currentTarget });
                }
              }}
              disabled={disabled || file.kind === 'symlink' || absolute === undefined}
            >
              {folder ? (
                open ? (
                  <IconChevronDownOutline14 />
                ) : (
                  <IconChevronRightOutline14 />
                )
              ) : (
                <span className="agent-files__indent" />
              )}
              {folder ? (
                open ? (
                  <IconFolderOpen16 />
                ) : (
                  <IconFolderClose16 />
                )
              ) : file.kind === 'symlink' ? (
                <IconLinkOutline16 />
              ) : (
                <IconCodeOutline16 />
              )}
              <span className="agent-files__file-label">
                <span>{file.name}</span>
                <span id={descriptionId} className="agent-files__file-path">
                  {absolute ?? 'Unavailable path'}
                </span>
              </span>
              {folder && changedFolders.has(file.path) ? (
                <span
                  className="agent-files__changes"
                  id={`${descriptionId}-changes`}
                  aria-label="Contains changed files"
                >
                  Changes
                </span>
              ) : null}
              {change ? (
                <span
                  className="agent-files__changes"
                  id={`${descriptionId}-changes`}
                  title="Lines changed in completed recorded edits"
                >
                  <FileChangeStats change={change} />
                </span>
              ) : null}
            </button>
          );
          return (
            <li key={file.path}>
              {renamable ? (
                <Menu
                  open={menu?.path === file.path && !disabled}
                  anchor={row}
                  placement="agent-files__row-menu"
                  label={`Actions for ${file.name}`}
                  items={[
                    {
                      id: 'rename',
                      label: 'Rename',
                      disabled: !!renameDisabledReason,
                      reason: renameDisabledReason,
                    },
                  ]}
                  onClose={() => setMenu(undefined)}
                  onSelect={() => {
                    if (!menu || disabled || renameDisabledReason) return;
                    setMenu(undefined);
                    onRename?.(file, menu.opener);
                  }}
                />
              ) : (
                row
              )}
              {folder && open ? (
                <div className="agent-files__children">
                  {loading.has(file.path) ? (
                    <AsyncStatus kind="loading" message="Loading…" />
                  ) : (
                    rows(file.path, level + 1)
                  )}
                  {!loading.has(file.path) && directories.get(file.path)?.length === 0 ? (
                    <p>Empty folder</p>
                  ) : null}
                </div>
              ) : null}
            </li>
          );
        })}
    </ul>
  );
  return rows(rootPath, 0);
}
