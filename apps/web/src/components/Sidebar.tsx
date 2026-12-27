import {
  Aperture,
  FolderOpen,
  HardDriveDownload,
  RefreshCw,
  Send,
  Settings,
  Briefcase,
  User,
  Film,
  Layers,
} from 'lucide-react';
import { AlbumSummary, AppConfig, IngestDevice, PhotoCategory } from '@eridani/shared';

export type ActiveTab = 'albums' | 'ingest' | 'sync' | 'publish' | 'settings';

interface SidebarProps {
  activeTab: ActiveTab;
  onSelectTab: (tab: ActiveTab) => void;
  albums: AlbumSummary[];
  devices: IngestDevice[];
  publishPendingCount: number;
  selectedCategory: PhotoCategory | 'all';
  onSelectCategory: (cat: PhotoCategory | 'all') => void;
  selectedYear: string | 'all';
  onSelectYear: (year: string | 'all') => void;
  nasReachable: boolean;
  config: AppConfig | null;
}

const CATEGORY_META: { id: PhotoCategory; label: string; icon: typeof Briefcase }[] = [
  { id: 'Work', label: 'Work', icon: Briefcase },
  { id: 'Personal', label: 'Personal', icon: User },
  { id: 'Analog', label: 'Analog', icon: Film },
];

export function Sidebar({
  activeTab,
  onSelectTab,
  albums,
  devices,
  publishPendingCount,
  selectedCategory,
  onSelectCategory,
  selectedYear,
  onSelectYear,
  nasReachable,
  config,
}: SidebarProps) {
  const pendingCount = albums.filter(
    (a) => a.syncStatus === 'local_only' || a.syncStatus === 'out_of_sync',
  ).length;

  const years = Array.from(new Set(albums.map((a) => a.year))).sort((a, b) => b.localeCompare(a));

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
            <span>Sync NAS</span>
          </span>
          {pendingCount > 0 && <span className="nav-count accent">{pendingCount}</span>}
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
          className={`nav-item ${activeTab === 'albums' && selectedCategory === 'all' ? 'active' : ''}`}
          onClick={() => {
            onSelectCategory('all');
            onSelectTab('albums');
          }}
        >
          <span className="nav-item-left">
            <Layers size={15} />
            <span>All Roots</span>
          </span>
          <span className="nav-count">{albums.length}</span>
        </button>

        {CATEGORY_META.map(({ id, label, icon: Icon }) => {
          const count = albums.filter((a) => a.category === id).length;
          return (
            <button
              key={id}
              id={`cat-${id.toLowerCase()}`}
              className={`nav-item ${activeTab === 'albums' && selectedCategory === id ? 'active' : ''}`}
              onClick={() => {
                onSelectCategory(id);
                onSelectTab('albums');
              }}
            >
              <span className="nav-item-left">
                <Icon size={15} />
                <span>{label}</span>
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
        <div className="nas-pill" title={config?.nasMode === 'ssh' ? config.nasSshHost : config?.nasLocalPath}>
          <span
            className={`dot ${
              config?.sandboxActive ? 'sandbox' : nasReachable ? 'online' : 'offline'
            }`}
          />
          <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
            {config?.sandboxActive
              ? 'Sandbox NAS Ready'
              : nasReachable
                ? `Synology (${config?.nasMode.toUpperCase()})`
                : 'NAS Offline'}
          </span>
        </div>
      </div>
    </aside>
  );
}
