import { useState } from 'react';
import {
  ArrowLeft,
  FolderOpen,
  FolderPlus,
  Pin,
  PinOff,
  Sparkles,
  Trash2,
} from 'lucide-react';
import {
  ArchiveInspectResult,
  ArchivesOverview,
  LibraryRoot,
  OpenArchiveRequest,
} from '@eridani/shared';
import { api } from '../api/client';
import { isDesktopApp, pickNativeDirectory } from '../api/desktop';
import { BrandMark } from './BrandMark';
import { FolderBrowserModal } from './FolderBrowserModal';

interface ArchiveLauncherProps {
  overview: ArchivesOverview;
  canDismiss: boolean;
  onClose?: () => void;
  onOpenArchive: (req: OpenArchiveRequest) => Promise<void>;
  onLaunchSandbox: () => Promise<void>;
  onOverviewChanged: (next: ArchivesOverview) => void;
  onNotify: (msg: string, kind?: 'success' | 'error') => void;
  launchingSandbox: boolean;
}

function slugifyRootId(raw: string): string {
  const s = raw
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '');
  return s || 'root';
}

export function ArchiveLauncher({
  overview,
  canDismiss,
  onClose,
  onOpenArchive,
  onLaunchSandbox,
  onOverviewChanged,
  onNotify,
  launchingSandbox,
}: ArchiveLauncherProps) {
  const [pathInput, setPathInput] = useState('');
  const [inspecting, setInspecting] = useState(false);
  const [opening, setOpening] = useState(false);
  const [showFolderBrowser, setShowFolderBrowser] = useState(false);
  const [pendingInit, setPendingInit] = useState<ArchiveInspectResult | null>(null);
  const [initName, setInitName] = useState('');
  const [initSingleRoot, setInitSingleRoot] = useState(false);
  const [initRoots, setInitRoots] = useState<LibraryRoot[]>([]);

  const handleInspectPath = async (rawPath: string) => {
    const trimmed = rawPath.trim();
    if (!trimmed) return;
    setInspecting(true);
    try {
      const info = await api.inspectArchive(trimmed);
      if (info.hasArchiveConfig) {
        setPendingInit(null);
        setOpening(true);
        try {
          await onOpenArchive({ path: info.path });
          onNotify(`Loaded "${info.existingName ?? info.suggestedName}" from .eridani/archive.json.`);
        } finally {
          setOpening(false);
        }
        return;
      }
      if (info.exists && !info.isDir) {
        onNotify(`"${info.path}" is a file, not a folder.`, 'error');
        return;
      }
      setPendingInit(info);
      setInitName(info.suggestedName);
      setInitSingleRoot(info.suggestedSingleRoot);
      setInitRoots(info.suggestedRoots);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to inspect folder', 'error');
    } finally {
      setInspecting(false);
    }
  };

  const handleBrowseFolder = async () => {
    if (isDesktopApp()) {
      const picked = await pickNativeDirectory(pathInput || undefined);
      if (picked) {
        setPathInput(picked);
        await handleInspectPath(picked);
      }
      return;
    }
    setShowFolderBrowser(true);
  };

  const handleConfirmInit = async () => {
    if (!pendingInit) return;
    setOpening(true);
    try {
      const roots: LibraryRoot[] = initSingleRoot
        ? [
            {
              id: 'default',
              path: '',
              label: initName.trim() || pendingInit.suggestedName,
              icon: 'camera',
              publishByDefault: true,
            },
          ]
        : initRoots;
      await onOpenArchive({
        path: pendingInit.path,
        name: initName.trim() || pendingInit.suggestedName,
        roots,
        createIfMissing: !pendingInit.exists,
      });
      setPendingInit(null);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to open archive', 'error');
    } finally {
      setOpening(false);
    }
  };

  const handleOpenRecent = async (path: string) => {
    setOpening(true);
    try {
      await onOpenArchive({ path });
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to open archive', 'error');
    } finally {
      setOpening(false);
    }
  };

  const handleTogglePin = async (archiveId: string, pinned: boolean) => {
    try {
      const next = await api.pinArchive(archiveId, pinned);
      onOverviewChanged(next);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to update pin state', 'error');
    }
  };

  const handleRemoveRecent = async (archiveId: string, name: string) => {
    try {
      const next = await api.removeRecentArchive(archiveId);
      onOverviewChanged(next);
      onNotify(`Removed "${name}" from recent archives (files untouched).`);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to remove recent archive', 'error');
    }
  };

  const handleToggleAutoOpen = async (checked: boolean) => {
    try {
      const next = await api.updateArchivePrefs({ autoOpenLastArchive: checked });
      onOverviewChanged(next);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to save startup preference', 'error');
    }
  };

  const toggleInitMode = (single: boolean) => {
    setInitSingleRoot(single);
    if (!single && (initRoots.length === 0 || (initRoots.length === 1 && initRoots[0].path === ''))) {
      setInitRoots([
        { id: 'library', path: 'Library', label: 'Library', icon: 'camera', publishByDefault: true },
        { id: 'private', path: 'Private', label: 'Private', icon: 'briefcase', publishByDefault: false },
      ]);
    }
  };

  return (
    <div className="archive-launcher" role="dialog" aria-modal="true" aria-label="Eridani Archive Launcher">
      <div className="archive-launcher-card">
        <div className="archive-launcher-header">
          <div className="brand" style={{ padding: 0 }}>
            <div className="brand-mark" style={{ width: 34, height: 34 }}>
              <BrandMark size={26} />
            </div>
            <div>
              <div className="brand-title" style={{ fontSize: 17 }}>Eridani</div>
              <div className="brand-sub">Choose a photo archive folder to open</div>
            </div>
          </div>

          {canDismiss && onClose && (
            <button type="button" className="btn btn-sm" onClick={onClose}>
              <ArrowLeft size={14} />
              Back to {overview.activeArchive?.name ?? 'Archive'}
            </button>
          )}
        </div>

        <section className="archive-launcher-section">
          <div className="archive-launcher-section-title">Open or Create Archive</div>
          <form
            className="archive-path-form"
            onSubmit={(e) => {
              e.preventDefault();
              handleInspectPath(pathInput);
            }}
          >
            <input
              id="launcher-path-input"
              className="input mono"
              style={{ flex: 1 }}
              placeholder="/path/to/PhotoArchive or ~/Pictures/ClientWork"
              value={pathInput}
              onChange={(e) => setPathInput(e.target.value)}
            />
            <button
              id="btn-launcher-browse"
              type="button"
              className="btn"
              onClick={handleBrowseFolder}
              disabled={inspecting || opening}
            >
              <FolderOpen size={15} />
              Browse…
            </button>
            <button
              id="btn-launcher-open-path"
              type="submit"
              className="btn btn-primary"
              disabled={!pathInput.trim() || inspecting || opening}
            >
              {inspecting ? 'Checking…' : 'Open Path'}
            </button>
          </form>

          {pendingInit && (
            <div className="archive-init-box">
              <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 10 }}>
                <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                  <FolderPlus size={16} style={{ color: 'var(--accent)' }} />
                  <strong>Initialize Archive Configuration</strong>
                </div>
                <span className="scope-pill scope-pill-archive">Creates .eridani/archive.json</span>
              </div>
              <p className="archive-init-note">
                {pendingInit.exists ? (
                  <>
                    No <span className="mono">.eridani/archive.json</span> found in{' '}
                    <span className="mono">{pendingInit.path}</span>. Eridani will save portable
                    archive settings there (without modifying any photos) so this archive keeps its
                    layout across devices.
                  </>
                ) : (
                  <>
                    Folder <span className="mono">{pendingInit.path}</span> does not exist yet and
                    will be created along with <span className="mono">.eridani/archive.json</span>.
                  </>
                )}
              </p>

              {pendingInit.exists && !pendingInit.writable && (
                <div className="archive-readonly-banner">
                  This folder appears read-only. You can still browse it, and device-local settings
                  will be stored in <span className="mono">~/.eridani/</span>.
                </div>
              )}

              <div className="field-row">
                <div className="field">
                  <label htmlFor="init-archive-name">Archive Name</label>
                  <input
                    id="init-archive-name"
                    className="input"
                    value={initName}
                    onChange={(e) => setInitName(e.target.value)}
                  />
                </div>
                <div className="field">
                  <label>Folder Layout</label>
                  <div className="segmented" style={{ alignSelf: 'flex-start' }}>
                    <button
                      type="button"
                      className={initSingleRoot ? 'active' : ''}
                      onClick={() => toggleInitMode(true)}
                    >
                      Single-Root
                    </button>
                    <button
                      type="button"
                      className={!initSingleRoot ? 'active' : ''}
                      onClick={() => toggleInitMode(false)}
                    >
                      Multi-Root
                    </button>
                  </div>
                </div>
              </div>

              {!initSingleRoot && (
                <div className="field">
                  <label>Top-level Library Roots</label>
                  <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                    {initRoots.map((root, idx) => (
                      <div key={idx} style={{ display: 'grid', gridTemplateColumns: '1fr 1fr auto', gap: 8, alignItems: 'center' }}>
                        <input
                          className="input mono"
                          value={root.path}
                          placeholder="Folder"
                          onChange={(e) => {
                            const next = initRoots.slice();
                            next[idx] = {
                              ...root,
                              path: e.target.value,
                              id: slugifyRootId(e.target.value || root.id),
                            };
                            setInitRoots(next);
                          }}
                        />
                        <input
                          className="input"
                          value={root.label}
                          placeholder="Label"
                          onChange={(e) => {
                            const next = initRoots.slice();
                            next[idx] = { ...root, label: e.target.value };
                            setInitRoots(next);
                          }}
                        />
                        <button
                          type="button"
                          className="btn btn-ghost btn-sm"
                          disabled={initRoots.length <= 1}
                          onClick={() => setInitRoots(initRoots.filter((_, i) => i !== idx))}
                          title="Remove root"
                        >
                          <Trash2 size={13} />
                        </button>
                      </div>
                    ))}
                  </div>
                </div>
              )}

              <div style={{ display: 'flex', gap: 8, justifyContent: 'flex-end', marginTop: 4 }}>
                <button type="button" className="btn btn-sm" onClick={() => setPendingInit(null)}>
                  Cancel
                </button>
                <button
                  id="btn-launcher-confirm-init"
                  type="button"
                  className="btn btn-primary btn-sm"
                  disabled={opening}
                  onClick={handleConfirmInit}
                >
                  {opening ? 'Opening…' : 'Open Archive'}
                </button>
              </div>
            </div>
          )}
        </section>

        <section className="archive-launcher-section">
          <div className="archive-launcher-section-title">Recent &amp; Pinned Archives</div>
          {overview.recentArchives.length === 0 ? (
            <div className="archive-list-empty">
              No recent archives yet. Pick a folder above or launch the Safe Local Sandbox to explore.
            </div>
          ) : (
            <div className="archive-list">
              {overview.recentArchives.map((item) => (
                <div
                  key={item.archiveId}
                  className={`archive-list-item ${!item.exists ? 'offline' : ''} ${item.isActive ? 'active' : ''}`}
                >
                  <button
                    type="button"
                    className="archive-list-main"
                    disabled={!item.exists || opening}
                    onClick={() => handleOpenRecent(item.path)}
                  >
                    <span className={`dot ${item.exists ? 'online' : 'offline'}`} />
                    <span style={{ minWidth: 0, textAlign: 'left' }}>
                      <span className="archive-item-title-row">
                        <span className="archive-item-name">{item.name}</span>
                        {item.isActive && <span className="scope-pill scope-pill-archive">Active</span>}
                        {!item.exists && <span className="scope-pill scope-pill-device">Unavailable</span>}
                        {item.hasArchiveConfig && item.exists && (
                          <span className="archive-item-meta">Portable config</span>
                        )}
                      </span>
                      <span className="archive-item-path mono">{item.path}</span>
                    </span>
                  </button>
                  <div className="archive-list-actions">
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm"
                      title={item.pinned ? 'Unpin archive' : 'Pin archive'}
                      onClick={() => handleTogglePin(item.archiveId, !item.pinned)}
                    >
                      {item.pinned ? (
                        <PinOff size={14} style={{ color: 'var(--accent)' }} />
                      ) : (
                        <Pin size={14} />
                      )}
                    </button>
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm"
                      title="Remove from recent list (keeps files on disk)"
                      onClick={() => handleRemoveRecent(item.archiveId, item.name)}
                    >
                      <Trash2 size={14} />
                    </button>
                  </div>
                </div>
              ))}
            </div>
          )}
        </section>

        <div className="archive-launcher-footer">
          <label className="archive-autoopen-toggle">
            <input
              id="chk-auto-open-archive"
              type="checkbox"
              checked={overview.autoOpenLastArchive}
              onChange={(e) => handleToggleAutoOpen(e.target.checked)}
            />
            <span>Automatically open my last archive on startup</span>
          </label>

          <button
            id="btn-launcher-sandbox"
            type="button"
            className="btn btn-sm"
            onClick={onLaunchSandbox}
            disabled={launchingSandbox || opening}
          >
            <Sparkles size={14} />
            {launchingSandbox ? 'Initializing Sandbox…' : 'Launch Safe Local Sandbox'}
          </button>
        </div>
      </div>

      {showFolderBrowser && (
        <FolderBrowserModal
          initialPath={pathInput || overview.activeArchive?.path}
          onClose={() => setShowFolderBrowser(false)}
          onSelect={(chosen) => {
            setShowFolderBrowser(false);
            setPathInput(chosen);
            handleInspectPath(chosen);
          }}
        />
      )}
    </div>
  );
}
