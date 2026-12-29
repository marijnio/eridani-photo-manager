import { useEffect, useMemo, useState } from 'react';
import { ChevronRight, Folder, FolderTree, HardDrive, LayoutGrid, Search, Sparkles, Sliders } from 'lucide-react';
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
type ViewMode = 'grid' | 'folders';

interface FolderBucket {
  name: string;
  albumCount: number;
  photoCount: number;
  pendingCount: number;
  conflictCount: number;
  totalBytes: number;
}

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
  const [viewMode, setViewMode] = useState<ViewMode>('grid');
  const [currentFolderPath, setCurrentFolderPath] = useState<string[]>([]);

  useEffect(() => {
    setCurrentFolderPath([]);
  }, [selectedRootId]);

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
        const segs = (album.parentSegments ?? []).join(' ');
        const hay = `${album.title} ${album.folderName} ${album.rootLabel} ${album.year ?? ''} ${segs}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [albums, selectedRootId, selectedYear, statusFilter, query]);

  const { childFolders, directAlbums } = useMemo(() => {
    if (viewMode !== 'folders') {
      return { childFolders: [] as FolderBucket[], directAlbums: filtered };
    }
    const foldersMap = new Map<string, FolderBucket>();
    const direct: AlbumSummary[] = [];

    for (const album of filtered) {
      const fullPath =
        selectedRootId === 'all'
          ? [album.rootLabel, ...(album.parentSegments ?? [])]
          : [...(album.parentSegments ?? [])];

      let matchesPrefix = true;
      for (let i = 0; i < currentFolderPath.length; i += 1) {
        if (fullPath[i] !== currentFolderPath[i]) {
          matchesPrefix = false;
          break;
        }
      }
      if (!matchesPrefix) continue;

      if (fullPath.length === currentFolderPath.length) {
        direct.push(album);
      } else {
        const nextSeg = fullPath[currentFolderPath.length];
        let bucket = foldersMap.get(nextSeg);
        if (!bucket) {
          bucket = {
            name: nextSeg,
            albumCount: 0,
            photoCount: 0,
            pendingCount: 0,
            conflictCount: 0,
            totalBytes: 0,
          };
          foldersMap.set(nextSeg, bucket);
        }
        bucket.albumCount += 1;
        bucket.photoCount += album.localPhotoCount;
        bucket.totalBytes += album.hasLocal ? album.localBytes : album.cloudBytes;
        if (album.hasPendingChanges) bucket.pendingCount += 1;
        if (album.syncStatus === 'conflict') bucket.conflictCount += 1;
      }
    }

    const sortedFolders = Array.from(foldersMap.values()).sort((a, b) =>
      b.name.localeCompare(a.name, undefined, { numeric: true }),
    );
    return { childFolders: sortedFolders, directAlbums: direct };
  }, [viewMode, filtered, currentFolderPath, selectedRootId]);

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

  const renderAlbumCard = (album: AlbumSummary) => {
    const thumbs = album.coverThumbnails.slice(0, 3);
    const coverClass =
      thumbs.length >= 3
        ? 'thumbs-3'
        : thumbs.length === 2
          ? 'thumbs-2'
          : 'thumbs-1';
    const displaySize = album.hasLocal ? album.localBytes : album.cloudBytes;
    const breadcrumb = (album.parentSegments ?? []).filter((s) => s !== album.year);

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
                {breadcrumb.length > 0 && (
                  <span className="album-breadcrumb"> · {breadcrumb.join(' / ')}</span>
                )}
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
              {(album.exportCount ?? 0) > 0 && (
                <span className="mono export-count-chip">
                  {album.exportCount} exp
                </span>
              )}
            </div>
            <span className="mono">{formatBytes(displaySize)}</span>
          </div>
        </div>
      </button>
    );
  };

  return (
    <div>
      <div className="filter-bar">
        <div className="search-box">
          <Search size={15} />
          <input
            id="album-search"
            className="input"
            type="search"
            placeholder="Filter albums by title, date, folder, or year..."
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
        </div>

        <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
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

          <div className="segmented" role="group" aria-label="Album view mode">
            <button
              id="btn-view-grid"
              type="button"
              className={viewMode === 'grid' ? 'active' : ''}
              onClick={() => setViewMode('grid')}
              title="Flat grid view"
            >
              <LayoutGrid size={13} style={{ marginRight: 4, verticalAlign: -2 }} />
              Grid
            </button>
            <button
              id="btn-view-folders"
              type="button"
              className={viewMode === 'folders' ? 'active' : ''}
              onClick={() => setViewMode('folders')}
              title="Browse by folder hierarchy"
            >
              <FolderTree size={13} style={{ marginRight: 4, verticalAlign: -2 }} />
              Folders
            </button>
          </div>
        </div>
      </div>

      {viewMode === 'folders' && (
        <div className="folder-breadcrumb-bar" aria-label="Folder breadcrumbs">
          <button
            type="button"
            className={`folder-crumb ${currentFolderPath.length === 0 ? 'active' : ''}`}
            onClick={() => setCurrentFolderPath([])}
          >
            All
          </button>
          {currentFolderPath.map((seg, idx) => (
            <span key={`${seg}-${idx}`} style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}>
              <ChevronRight size={13} style={{ color: 'var(--text-muted)' }} />
              <button
                type="button"
                className={`folder-crumb ${idx === currentFolderPath.length - 1 ? 'active' : ''}`}
                onClick={() => setCurrentFolderPath(currentFolderPath.slice(0, idx + 1))}
              >
                {seg}
              </button>
            </span>
          ))}
        </div>
      )}

      {filtered.length === 0 ? (
        <div className="empty-state" style={{ marginTop: 24 }}>
          <h2>No matching albums</h2>
          <p>Try clearing your search or sync status filter.</p>
        </div>
      ) : viewMode === 'folders' ? (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 16 }}>
          {childFolders.length > 0 && (
            <div className="folder-card-grid">
              {childFolders.map((folder) => (
                <button
                  key={folder.name}
                  type="button"
                  className="folder-nav-card"
                  onClick={() => setCurrentFolderPath([...currentFolderPath, folder.name])}
                >
                  <div className="folder-nav-icon">
                    <Folder size={20} />
                  </div>
                  <div style={{ minWidth: 0, flex: 1, textAlign: 'left' }}>
                    <div className="folder-nav-title">{folder.name}</div>
                    <div className="folder-nav-meta">
                      <span>{folder.albumCount} album{folder.albumCount === 1 ? '' : 's'}</span>
                      <span>· {folder.photoCount} shots</span>
                      <span>· {formatBytes(folder.totalBytes)}</span>
                    </div>
                  </div>
                  <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
                    {folder.conflictCount > 0 && (
                      <span className="badge badge-conflict">{folder.conflictCount}</span>
                    )}
                    {folder.conflictCount === 0 && folder.pendingCount > 0 && (
                      <span className="badge badge-local_ahead">{folder.pendingCount}</span>
                    )}
                    <ChevronRight size={15} style={{ color: 'var(--text-muted)' }} />
                  </div>
                </button>
              ))}
            </div>
          )}

          {directAlbums.length > 0 && (
            <div className="album-grid">{directAlbums.map(renderAlbumCard)}</div>
          )}

          {childFolders.length === 0 && directAlbums.length === 0 && (
            <div className="empty-state" style={{ marginTop: 12 }}>
              <h2>No albums at this folder level</h2>
              <p>Navigate back up using the breadcrumb trail above.</p>
            </div>
          )}
        </div>
      ) : (
        <div className="album-grid">{filtered.map(renderAlbumCard)}</div>
      )}
    </div>
  );
}

export function SyncBadge({ status }: { status: AlbumSyncStatus }) {
  return <span className={`badge badge-${status}`}>{statusLabel(status)}</span>;
}
