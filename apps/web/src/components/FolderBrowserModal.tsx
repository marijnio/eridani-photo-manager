import { useCallback, useEffect, useState } from 'react';
import {
  ArrowUp,
  Folder,
  FolderCheck,
  FolderPlus,
  HardDrive,
  Home,
  Image as ImageIcon,
  X,
} from 'lucide-react';
import { FsBrowseResponse } from '@eridani/shared';
import { api } from '../api/client';

interface FolderBrowserModalProps {
  initialPath?: string;
  title?: string;
  subtitle?: string;
  onSelect: (path: string) => void;
  onClose: () => void;
}

function shortcutIcon(kind: string) {
  switch (kind) {
    case 'home':
      return Home;
    case 'pictures':
      return ImageIcon;
    case 'volume':
    case 'root':
      return HardDrive;
    default:
      return Folder;
  }
}

export function FolderBrowserModal({
  initialPath,
  title = 'Select Archive Folder',
  subtitle = 'Choose an existing photo library folder or create a new one.',
  onSelect,
  onClose,
}: FolderBrowserModalProps) {
  const [data, setData] = useState<FsBrowseResponse | null>(null);
  const [pathInput, setPathInput] = useState(initialPath ?? '');
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [creatingFolder, setCreatingFolder] = useState(false);
  const [newFolderName, setNewFolderName] = useState('');

  const loadDir = useCallback(async (target?: string) => {
    setLoading(true);
    setError(null);
    try {
      const res = await api.browseDirectories(target);
      setData(res);
      setPathInput(res.currentPath);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Unable to browse directory');
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    loadDir(initialPath);
  }, [initialPath, loadDir]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [onClose]);

  const handleCreateFolder = async () => {
    if (!data || !newFolderName.trim()) return;
    setError(null);
    try {
      const res = await api.createDirectory(data.currentPath, newFolderName.trim());
      setCreatingFolder(false);
      setNewFolderName('');
      await loadDir(res.path);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to create folder');
    }
  };

  return (
    <div className="folder-browser-backdrop" role="dialog" aria-modal="true" aria-label={title}>
      <div className="folder-browser-modal">
        <div className="folder-browser-header">
          <div>
            <h3>{title}</h3>
            <p>{subtitle}</p>
          </div>
          <button type="button" className="btn btn-ghost btn-sm" onClick={onClose} aria-label="Close">
            <X size={16} />
          </button>
        </div>

        {data && data.shortcuts.length > 0 && (
          <div className="folder-browser-shortcuts">
            {data.shortcuts.map((sc) => {
              const Icon = shortcutIcon(sc.kind);
              const active = data.currentPath === sc.path;
              return (
                <button
                  key={sc.path}
                  type="button"
                  className={`btn btn-sm ${active ? 'btn-primary' : ''}`}
                  onClick={() => loadDir(sc.path)}
                >
                  <Icon size={13} />
                  {sc.label}
                </button>
              );
            })}
          </div>
        )}

        <form
          className="folder-browser-pathbar"
          onSubmit={(e) => {
            e.preventDefault();
            loadDir(pathInput);
          }}
        >
          <button
            type="button"
            className="btn btn-sm"
            disabled={!data?.parentPath || loading}
            onClick={() => data?.parentPath && loadDir(data.parentPath)}
            title="Parent directory"
          >
            <ArrowUp size={14} />
          </button>
          <input
            className="input mono"
            style={{ flex: 1 }}
            value={pathInput}
            onChange={(e) => setPathInput(e.target.value)}
            aria-label="Directory path"
          />
          <button type="submit" className="btn btn-sm" disabled={loading}>
            Go
          </button>
          <button
            type="button"
            className="btn btn-sm"
            onClick={() => {
              setCreatingFolder((v) => !v);
              setNewFolderName('');
            }}
            title="Create new folder"
          >
            <FolderPlus size={14} />
            New Folder
          </button>
        </form>

        {creatingFolder && (
          <div className="folder-browser-mkdir">
            <input
              className="input"
              style={{ flex: 1 }}
              placeholder="New folder name (e.g. PhotoArchive)"
              value={newFolderName}
              onChange={(e) => setNewFolderName(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter') {
                  e.preventDefault();
                  handleCreateFolder();
                }
              }}
              autoFocus
            />
            <button
              type="button"
              className="btn btn-primary btn-sm"
              disabled={!newFolderName.trim()}
              onClick={handleCreateFolder}
            >
              Create
            </button>
            <button type="button" className="btn btn-sm" onClick={() => setCreatingFolder(false)}>
              Cancel
            </button>
          </div>
        )}

        {error && <div className="folder-browser-error">{error}</div>}

        <div className="folder-browser-list">
          {loading ? (
            <div className="folder-browser-empty">Loading folders…</div>
          ) : !data || data.entries.length === 0 ? (
            <div className="folder-browser-empty">No subfolders here. You can still select this folder.</div>
          ) : (
            data.entries.map((entry) => (
              <button
                key={entry.path}
                type="button"
                className="folder-browser-row"
                onClick={() => loadDir(entry.path)}
              >
                <span className="folder-browser-row-left">
                  {entry.hasArchiveConfig ? (
                    <FolderCheck size={16} style={{ color: 'var(--accent)', flexShrink: 0 }} />
                  ) : (
                    <Folder size={16} style={{ color: 'var(--text-secondary)', flexShrink: 0 }} />
                  )}
                  <span className="folder-browser-name">{entry.name}</span>
                </span>
                <span className="folder-browser-badges">
                  {entry.hasArchiveConfig && (
                    <span className="scope-pill scope-pill-archive">Eridani Archive</span>
                  )}
                  {!entry.writable && <span className="scope-pill scope-pill-device">Read-only</span>}
                </span>
              </button>
            ))
          )}
        </div>

        <div className="folder-browser-footer">
          <span className="mono folder-browser-current" title={data?.currentPath}>
            {data?.currentPath ?? ''}
          </span>
          <div style={{ display: 'flex', gap: 8 }}>
            <button type="button" className="btn" onClick={onClose}>
              Cancel
            </button>
            <button
              id="btn-folder-browser-select"
              type="button"
              className="btn btn-primary"
              disabled={!data}
              onClick={() => data && onSelect(data.currentPath)}
            >
              Select This Folder
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
