import { useMemo, useState } from 'react';
import { Folder, HardDrive, Search, Sparkles, Sliders } from 'lucide-react';
import { AlbumSummary, AlbumSyncStatus } from '@eridani/shared';
import { resolveMediaUrl } from '../api/client';
import { formatBytes, statusLabel } from '../utils/format';

interface AlbumGridProps {
  albums: AlbumSummary[];
  selectedRootId: string | 'all';
  selectedYear: string | 'all';
  onOpenAlbum: (albumId: string) => void;
  onLaunchSandbox: () => void;
  onGoSettings: () => void;
  launchingSandbox: boolean;
}

type StatusFilter = 'all' | 'pending' | 'conflict' | 'synced' | 'cloud_only';

export function AlbumGrid({
  albums,
  selectedRootId,
  selectedYear,
  onOpenAlbum,
  onLaunchSandbox,
  onGoSettings,
  launchingSandbox,
}: AlbumGridProps) {
  const [query, setQuery] = useState('');
  const [statusFilter, setStatusFilter] = useState<StatusFilter>('all');

  const hasConflicts = albums.some((a) => a.syncStatus === 'conflict');

  const filtered = useMemo(() => {
    return albums.filter((album) => {
      if (selectedRootId !== 'all' && album.rootId !== selectedRootId) return false;
      if (selectedYear !== 'all' && album.year !== selectedYear) return false;
      if (statusFilter === 'pending') {
        if (
          album.syncStatus !== 'local_only' &&
          album.syncStatus !== 'local_ahead' &&
          album.syncStatus !== 'cloud_ahead' &&
          album.syncStatus !== 'conflict'
        )
          return false;
      } else if (statusFilter === 'conflict') {
        if (album.syncStatus !== 'conflict') return false;
      } else if (statusFilter === 'synced') {
        if (album.syncStatus !== 'synced') return false;
      } else if (statusFilter === 'cloud_only') {
        if (album.syncStatus !== 'cloud_only') return false;
      }
      if (query.trim()) {
        const q = query.trim().toLowerCase();
        const hay = `${album.title} ${album.folderName} ${album.rootLabel} ${album.year ?? ''}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [albums, selectedRootId, selectedYear, statusFilter, query]);

  if (albums.length === 0) {
    return (
      <div className="empty-state">
        <h2>No photo albums found yet</h2>
        <p>
          Eridani reads your real folder tree directly—no catalog import required. Configure your
          library roots (single-root or multi-root, any folder depth) and cloud storage in Settings,
          or launch a self-contained local sandbox to try ingest, multi-editor sidecars, and rsync
          sync risk-free.
        </p>
        <div style={{ display: 'flex', gap: 10, marginTop: 6, flexWrap: 'wrap' }}>
          <button
            id="btn-launch-sandbox"
            className="btn btn-primary"
            onClick={onLaunchSandbox}
            disabled={launchingSandbox}
          >
            <Sparkles size={15} />
            {launchingSandbox ? 'Creating Sandbox...' : 'Launch Safe Local Sandbox'}
          </button>
          <button id="btn-configure-folders" className="btn" onClick={onGoSettings}>
            <Sliders size={15} />
            Configure Local &amp; Cloud
          </button>
        </div>
      </div>
    );
  }

  return (
    <div>
      <div className="filter-bar">
        <div className="search-box">
          <Search size={15} />
          <input
            id="album-search"
            className="input"
            type="search"
            placeholder="Filter albums by title, date, or year..."
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
        </div>

        <div className="segmented" role="group" aria-label="Filter albums by sync status">
          {(
            [
              ['all', 'All'],
              ['pending', 'Needs Sync'],
              ...(hasConflicts ? ([['conflict', 'Conflicts']] as [StatusFilter, string][]) : []),
              ['synced', 'Synced'],
              ['cloud_only', 'Cloud Only'],
            ] as [StatusFilter, string][]
          ).map(([key, label]) => (
            <button
              key={key}
              className={statusFilter === key ? 'active' : ''}
              onClick={() => setStatusFilter(key)}
            >
              {label}
            </button>
          ))}
        </div>
      </div>

      {filtered.length === 0 ? (
        <div className="empty-state" style={{ marginTop: 24 }}>
          <h2>No matching albums</h2>
          <p>Try clearing your search or sync status filter.</p>
        </div>
      ) : (
        <div className="album-grid">
          {filtered.map((album) => {
            const thumbs = album.coverThumbnails.slice(0, 3);
            const coverClass =
              thumbs.length >= 3
                ? 'thumbs-3'
                : thumbs.length === 2
                  ? 'thumbs-2'
                  : 'thumbs-1';
            const displaySize = album.hasLocal ? album.localBytes : album.cloudBytes;

            return (
              <button
                key={album.id}
                className="album-card"
                onClick={() => onOpenAlbum(album.id)}
              >
                <div className={`album-cover ${coverClass}`}>
                  {thumbs.length > 0 ? (
                    thumbs.map((url, idx) => (
                      <img key={url} src={resolveMediaUrl(url)} alt={`${album.title} preview ${idx + 1}`} loading="lazy" />
                    ))
                  ) : (
                    <div className="album-cover-empty">
                      {album.syncStatus === 'cloud_only' ? (
                        <>
                          <HardDrive size={22} />
                          <span>In cloud only (pull to view)</span>
                        </>
                      ) : (
                        <>
                          <Folder size={22} />
                          <span>Empty album</span>
                        </>
                      )}
                    </div>
                  )}
                </div>

                <div className="album-card-body">
                  <div className="album-card-top">
                    <div style={{ minWidth: 0 }}>
                      <div className="album-date">
                        {album.datePrefix ?? album.year ?? album.rootLabel}
                      </div>
                      <div className="album-title">{album.title}</div>
                    </div>
                    <SyncBadge status={album.syncStatus} />
                  </div>

                  <div className="album-meta-row">
                    <div className="meta-chips">
                      <span className="cat-tag">{album.rootLabel}</span>
                      <span className="mono">
                        {album.localPhotoCount} shot{album.localPhotoCount === 1 ? '' : 's'}
                      </span>
                      {album.editedCount > 0 && (
                        <span className="mono" style={{ color: 'var(--accent)' }}>
                          {album.editedCount} edited
                        </span>
                      )}
                    </div>
                    <span className="mono">{formatBytes(displaySize)}</span>
                  </div>
                </div>
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}

export function SyncBadge({ status }: { status: AlbumSyncStatus }) {
  return <span className={`badge badge-${status}`}>{statusLabel(status)}</span>;
}
