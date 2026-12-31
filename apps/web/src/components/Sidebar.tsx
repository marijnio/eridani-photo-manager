import { useEffect, useRef, useState } from 'react';
import {
  Bookmark,
  BookOpen,
  Briefcase,
  Camera,
  Check,
  ChevronsUpDown,
  ExternalLink,
  Film,
  Folder,
  FolderOpen,
  Globe,
  HardDrive,
  HardDriveDownload,
  Layers,
  RefreshCw,
  Search,
  Send,
  Settings,
  Star,
  User,
} from 'lucide-react';
import { AlbumSummary, AppConfig, ArchivesOverview, IngestDevice } from '@eridani/shared';
import { docsUrl } from '../utils/docs';
import { formatBytes } from '../utils/format';
import { BrandMark } from './BrandMark';

export type ActiveTab =
  | 'albums'
  | 'collections'
  | 'search'
  | 'ingest'
  | 'sync'
  | 'storage'
  | 'publish'
  | 'settings';

interface SidebarProps {
  activeTab: ActiveTab;
  onSelectTab: (tab: ActiveTab) => void;
  albums: AlbumSummary[];
  collectionsCount: number;
  devices: IngestDevice[];
  publishPendingCount: number;
  selectedRootId: string | 'all';
  onSelectRoot: (rootId: string | 'all') => void;
  selectedYear: string | 'all';
  onSelectYear: (year: string | 'all') => void;
  cloudReachable: boolean;
  cloudLabel: string;
  config: AppConfig | null;
  archivesOverview: ArchivesOverview | null;
  onSwitchArchive: (path: string) => void;
  onOpenArchiveLauncher: () => void;
}

function getRootIcon(iconName: string) {
  switch (iconName) {
    case 'camera':
      return Camera;
    case 'briefcase':
      return Briefcase;
    case 'user':
      return User;
    case 'film':
      return Film;
    case 'star':
      return Star;
    case 'globe':
      return Globe;
    default:
      return Folder;
  }
}

export function Sidebar({
  activeTab,
  onSelectTab,
  albums,
  collectionsCount,
  devices,
  publishPendingCount,
  selectedRootId,
  onSelectRoot,
  selectedYear,
  onSelectYear,
  cloudReachable,
  cloudLabel,
  config,
  archivesOverview,
  onSwitchArchive,
  onOpenArchiveLauncher,
}: SidebarProps) {
  const [switcherOpen, setSwitcherOpen] = useState(false);
  const switcherRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!switcherOpen) return;
    const onDocClick = (e: MouseEvent) => {
      if (switcherRef.current && !switcherRef.current.contains(e.target as Node)) {
        setSwitcherOpen(false);
      }
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setSwitcherOpen(false);
    };
    document.addEventListener('mousedown', onDocClick);
    window.addEventListener('keydown', onKey);
    return () => {
      document.removeEventListener('mousedown', onDocClick);
      window.removeEventListener('keydown', onKey);
    };
  }, [switcherOpen]);

  const conflictCount = albums.filter((a) => a.syncStatus === 'conflict').length;
  const pendingCount = albums.filter(
    (a) =>
      a.syncStatus === 'local_only' ||
      a.syncStatus === 'local_ahead' ||
      a.syncStatus === 'cloud_ahead' ||
      a.syncStatus === 'conflict',
  ).length;

  const syncedReclaimableBytes = albums
    .filter((a) => a.syncStatus === 'synced' && a.hasLocal)
    .reduce((sum, a) => sum + a.localBytes, 0);

  const years = Array.from(
    new Set(albums.map((a) => a.year).filter((y): y is string => Boolean(y && y.trim()))),
  ).sort((a, b) => b.localeCompare(a));
  const roots = config?.roots ?? [];

  const activeArchiveName = config?.sandboxActive
    ? 'Safe Local Sandbox'
    : config?.archiveName || archivesOverview?.activeArchive?.name || 'Eridani Archive';
  const activeArchivePath = config?.localRoot || archivesOverview?.activeArchive?.path || '';
  const recentList = archivesOverview?.recentArchives ?? [];

  return (
    <aside className="sidebar" aria-label="Primary navigation">
      <div className="brand">
        <div className="brand-mark">
          <BrandMark size={20} />
        </div>
        <div>
          <div className="brand-title">Eridani</div>
          <div className="brand-sub">Folder-First Archive</div>
        </div>
      </div>

      <div className="archive-switcher" ref={switcherRef}>
        <button
          id="btn-archive-switcher"
          type="button"
          className={`archive-switcher-btn ${switcherOpen ? 'open' : ''}`}
          onClick={() => setSwitcherOpen((v) => !v)}
          title={activeArchivePath}
        >
          <span className="archive-switcher-text">
            <span className="archive-switcher-name">{activeArchiveName}</span>
            {activeArchivePath && (
              <span className="archive-switcher-path mono">{activeArchivePath}</span>
            )}
          </span>
          <ChevronsUpDown size={14} style={{ color: 'var(--text-muted)', flexShrink: 0 }} />
        </button>

        {switcherOpen && (
          <div className="archive-switcher-popover" role="menu" aria-label="Switch archive">
            {recentList.length > 0 && (
              <div className="archive-switcher-list">
                {recentList.map((item) => (
                  <button
                    key={item.archiveId}
                    type="button"
                    className={`archive-switcher-item ${item.isActive ? 'active' : ''}`}
                    disabled={!item.exists}
                    onClick={() => {
                      setSwitcherOpen(false);
                      if (!item.isActive) onSwitchArchive(item.path);
                    }}
                  >
                    <span className={`dot ${item.exists ? 'online' : 'offline'}`} />
                    <span className="archive-switcher-item-text">
                      <span className="archive-switcher-item-name">{item.name}</span>
                      <span className="archive-switcher-item-path mono">{item.path}</span>
                    </span>
                    {item.isActive && <Check size={13} style={{ color: 'var(--accent)', flexShrink: 0 }} />}
                  </button>
                ))}
              </div>
            )}
            <div className="archive-switcher-divider" />
            <button
              id="btn-switcher-manage"
              type="button"
              className="archive-switcher-action"
              onClick={() => {
                setSwitcherOpen(false);
                onOpenArchiveLauncher();
              }}
            >
              <FolderOpen size={14} />
              <span>Open or Manage Archives…</span>
            </button>
          </div>
        )}
      </div>

      <nav className="nav-section">
        <div className="nav-label">Workspace</div>
        <button
          id="nav-albums"
          className={`nav-item ${activeTab === 'albums' ? 'active' : ''}`}
          onClick={() => onSelectTab('albums')}
        >
          <span className="nav-item-left">
            <FolderOpen size={16} />
            <span>Albums</span>
          </span>
          <span className="nav-count">{albums.length}</span>
        </button>

        <button
          id="nav-collections"
          className={`nav-item ${activeTab === 'collections' ? 'active' : ''}`}
          onClick={() => onSelectTab('collections')}
        >
          <span className="nav-item-left">
            <Bookmark size={15} />
            <span>Collections</span>
          </span>
          {collectionsCount > 0 && <span className="nav-count">{collectionsCount}</span>}
        </button>

        <button
          id="nav-search"
          className={`nav-item ${activeTab === 'search' ? 'active' : ''}`}
          onClick={() => onSelectTab('search')}
        >
          <span className="nav-item-left">
            <Search size={15} />
            <span>Search</span>
          </span>
          <kbd className="nav-kbd">⌘K</kbd>
        </button>

        <button
          id="nav-ingest"
          className={`nav-item ${activeTab === 'ingest' ? 'active' : ''}`}
          onClick={() => onSelectTab('ingest')}
        >
          <span className="nav-item-left">
            <HardDriveDownload size={16} />
            <span>Ingest</span>
          </span>
          {devices.length > 0 && <span className="nav-count accent">{devices.length}</span>}
        </button>

        <button
          id="nav-sync"
          className={`nav-item ${activeTab === 'sync' ? 'active' : ''}`}
          onClick={() => onSelectTab('sync')}
        >
          <span className="nav-item-left">
            <RefreshCw size={16} />
            <span>Cloud Sync</span>
          </span>
          {pendingCount > 0 && (
            <span className={`nav-count ${conflictCount > 0 ? 'danger' : 'accent'}`}>
              {pendingCount}
            </span>
          )}
        </button>

        <button
          id="nav-storage"
          className={`nav-item ${activeTab === 'storage' ? 'active' : ''}`}
          onClick={() => onSelectTab('storage')}
        >
          <span className="nav-item-left">
            <HardDrive size={15} />
            <span>Storage</span>
          </span>
          {syncedReclaimableBytes > 0 && (
            <span className="nav-count">{formatBytes(syncedReclaimableBytes)}</span>
          )}
        </button>

        <button
          id="nav-publish"
          className={`nav-item ${activeTab === 'publish' ? 'active' : ''}`}
          onClick={() => onSelectTab('publish')}
        >
          <span className="nav-item-left">
            <Send size={15} />
            <span>Publish</span>
          </span>
          {publishPendingCount > 0 && (
            <span className="nav-count accent">{publishPendingCount}</span>
          )}
        </button>

        <button
          id="nav-settings"
          className={`nav-item ${activeTab === 'settings' ? 'active' : ''}`}
          onClick={() => onSelectTab('settings')}
        >
          <span className="nav-item-left">
            <Settings size={16} />
            <span>Settings</span>
          </span>
        </button>
      </nav>

      <div className="nav-section">
        <div className="nav-label">Archive Roots</div>
        <button
          id="cat-all"
          className={`nav-item ${activeTab === 'albums' && selectedRootId === 'all' ? 'active' : ''}`}
          onClick={() => {
            onSelectRoot('all');
            onSelectTab('albums');
          }}
        >
          <span className="nav-item-left">
            <Layers size={15} />
            <span>All Roots</span>
          </span>
          <span className="nav-count">{albums.length}</span>
        </button>

        {roots.map((root) => {
          const Icon = getRootIcon(root.icon);
          const count = albums.filter((a) => a.rootId === root.id).length;
          return (
            <button
              key={root.id}
              id={`root-${root.id.toLowerCase()}`}
              className={`nav-item ${activeTab === 'albums' && selectedRootId === root.id ? 'active' : ''}`}
              onClick={() => {
                onSelectRoot(root.id);
                onSelectTab('albums');
              }}
            >
              <span className="nav-item-left">
                <Icon size={15} />
                <span>{root.label}</span>
              </span>
              <span className="nav-count">{count}</span>
            </button>
          );
        })}
      </div>

      {years.length > 0 && (
        <div className="nav-section">
          <div className="nav-label">Year</div>
          <div className="year-pills">
            <button
              className={`year-pill ${selectedYear === 'all' ? 'active' : ''}`}
              onClick={() => {
                onSelectYear('all');
                onSelectTab('albums');
              }}
            >
              All
            </button>
            {years.map((y) => (
              <button
                key={y}
                className={`year-pill ${selectedYear === y ? 'active' : ''}`}
                onClick={() => {
                  onSelectYear(y);
                  onSelectTab('albums');
                }}
              >
                {y}
              </button>
            ))}
          </div>
        </div>
      )}

      <div className="sidebar-footer">
        <a
          className="sidebar-manual-link"
          href={docsUrl()}
          target="_blank"
          rel="noopener noreferrer"
          title="Open the Eridani User Manual"
        >
          <span className="nav-item-left">
            <BookOpen size={14} />
            <span>User Manual</span>
          </span>
          <ExternalLink size={12} style={{ opacity: 0.65 }} />
        </a>
        <div
          className="cloud-pill"
          title={config?.cloudMode === 'ssh' ? config.cloudSshHost : config?.cloudLocalPath}
        >
          <span
            className={`dot ${
              config?.sandboxActive ? 'sandbox' : cloudReachable ? 'online' : 'offline'
            }`}
          />
          <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
            {config?.sandboxActive
              ? 'Sandbox Cloud Ready'
              : cloudReachable
                ? `${cloudLabel} (${
                    config?.cloudMode === 'ssh'
                      ? 'SSH'
                      : config?.cloudMode === 'rclone'
                        ? 'rclone'
                        : 'Folder'
                  })`
                : `${cloudLabel} Offline`}
          </span>
        </div>
      </div>
    </aside>
  );
}
