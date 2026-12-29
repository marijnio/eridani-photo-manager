import {
  Aperture,
  BookOpen,
  Briefcase,
  Camera,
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
import { AlbumSummary, AppConfig, IngestDevice } from '@eridani/shared';
import { docsUrl } from '../utils/docs';
import { formatBytes } from '../utils/format';

export type ActiveTab = 'albums' | 'search' | 'ingest' | 'sync' | 'storage' | 'publish' | 'settings';

interface SidebarProps {
  activeTab: ActiveTab;
  onSelectTab: (tab: ActiveTab) => void;
  albums: AlbumSummary[];
  devices: IngestDevice[];
  publishPendingCount: number;
  selectedRootId: string | 'all';
  onSelectRoot: (rootId: string | 'all') => void;
  selectedYear: string | 'all';
  onSelectYear: (year: string | 'all') => void;
  cloudReachable: boolean;
  cloudLabel: string;
  config: AppConfig | null;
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
  devices,
  publishPendingCount,
  selectedRootId,
  onSelectRoot,
  selectedYear,
  onSelectYear,
  cloudReachable,
  cloudLabel,
  config,
}: SidebarProps) {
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

  return (
    <aside className="sidebar" aria-label="Primary navigation">
      <div className="brand">
        <div className="brand-mark">
          <Aperture size={16} />
        </div>
        <div>
          <div className="brand-title">Eridani</div>
          <div className="brand-sub">Folder-First Archive</div>
        </div>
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
