import { useState } from 'react';
import {
  CloudDownload,
  CloudUpload,
  Eye,
  HardDrive,
  RefreshCw,
  ShieldCheck,
} from 'lucide-react';
import { AlbumSummary, SyncDiffResult } from '@eridani/shared';
import { api } from '../api/client';
import { formatBytes } from '../utils/format';
import { SyncBadge } from './AlbumGrid';

interface SyncViewProps {
  albums: AlbumSummary[];
  nasReachable: boolean;
  nasError?: string;
  onRefresh: () => Promise<void>;
  onPushAlbum: (albumId: string) => Promise<void>;
  onPullAlbum: (albumId: string) => Promise<void>;
  onOffloadAlbum: (albumId: string) => Promise<void>;
  onOpenAlbum: (albumId: string) => void;
  busyAction: string | null;
  onNotify: (msg: string, kind?: 'success' | 'error') => void;
}

export function SyncView({
  albums,
  nasReachable,
  nasError,
  onRefresh,
  onPushAlbum,
  onPullAlbum,
  onOffloadAlbum,
  onOpenAlbum,
  busyAction,
  onNotify,
}: SyncViewProps) {
  const [diffs, setDiffs] = useState<Record<string, SyncDiffResult>>({});
  const [loadingDiffId, setLoadingDiffId] = useState<string | null>(null);
  const [confirmOffloadId, setConfirmOffloadId] = useState<string | null>(null);

  const localOnlyCount = albums.filter((a) => a.syncStatus === 'local_only').length;
  const outOfSyncCount = albums.filter((a) => a.syncStatus === 'out_of_sync').length;
  const syncedCount = albums.filter((a) => a.syncStatus === 'synced').length;
  const nasOnlyCount = albums.filter((a) => a.syncStatus === 'nas_only').length;

  const handlePreviewDiff = async (album: AlbumSummary) => {
    const direction = album.syncStatus === 'nas_only' ? 'pull' : 'push';
    setLoadingDiffId(album.id);
    try {
      const res = await api.previewDiff(album.id, direction);
      setDiffs((prev) => ({ ...prev, [album.id]: res }));
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Dry-run diff failed', 'error');
    } finally {
      setLoadingDiffId(null);
    }
  };

  return (
    <div>
      <div className="summary-strip">
        <div className="stat-tile">
          <span className="stat-label">Local Only</span>
          <span className="stat-value" style={{ color: 'var(--status-local)' }}>
            {localOnlyCount}
          </span>
        </div>
        <div className="stat-tile">
          <span className="stat-label">Edits Pending</span>
          <span className="stat-value" style={{ color: 'var(--status-pending)' }}>
            {outOfSyncCount}
          </span>
        </div>
        <div className="stat-tile">
          <span className="stat-label">Synced (Mac + NAS)</span>
          <span className="stat-value" style={{ color: 'var(--status-synced)' }}>
            {syncedCount}
          </span>
        </div>
        <div className="stat-tile">
          <span className="stat-label">Archived on NAS</span>
          <span className="stat-value" style={{ color: 'var(--text-secondary)' }}>
            {nasOnlyCount}
          </span>
        </div>
      </div>

      {!nasReachable && (
        <div
          className="panel-card"
          style={{ marginBottom: 18, borderColor: 'rgba(217, 107, 107, 0.35)' }}
        >
          <div style={{ fontWeight: 600, color: 'var(--status-danger)' }}>
            Synology NAS is currently unreachable
          </div>
          <div style={{ fontSize: 13, color: 'var(--text-secondary)' }}>
            {nasError || 'Check your SSH connection or mounted share in Settings.'}
          </div>
        </div>
      )}

      <div
        style={{
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'space-between',
          marginBottom: 14,
        }}
      >
        <div style={{ fontSize: 13, color: 'var(--text-secondary)' }}>
          All transfers use <span className="mono">rsync</span> with dry-run previews and checksum
          verification before offloading from Mac.
        </div>
        <button className="btn btn-sm" onClick={() => onRefresh()}>
          <RefreshCw size={14} />
          Refresh Status
        </button>
      </div>

      <div className="sync-list">
        {albums.map((album) => {
          const diff = diffs[album.id];
          const canPush =
            nasReachable && (album.syncStatus === 'local_only' || album.syncStatus === 'out_of_sync');
          const canPull = nasReachable && album.syncStatus === 'nas_only';
          const canOffload = nasReachable && album.syncStatus === 'synced' && album.hasLocal;

          return (
            <div key={album.id} className="sync-row">
              <div className="sync-row-main">
                <div className="sync-row-info">
                  <div style={{ display: 'flex', alignItems: 'center', gap: 9 }}>
                    <button
                      className="btn-ghost"
                      style={{
                        border: 'none',
                        padding: 0,
                        fontWeight: 600,
                        fontSize: 14.5,
                        color: 'var(--text-primary)',
                      }}
                      onClick={() => onOpenAlbum(album.id)}
                    >
                      {album.title}
                    </button>
                    <SyncBadge status={album.syncStatus} />
                  </div>
                  <div className="mono" style={{ fontSize: 12, color: 'var(--text-muted)' }}>
                    {album.id} · Mac:{' '}
                    {album.hasLocal
                      ? `${album.localFileCount} files (${formatBytes(album.localBytes)})`
                      : '—'}{' '}
                    · NAS:{' '}
                    {album.hasNas
                      ? `${album.nasFileCount} files (${formatBytes(album.nasBytes)})`
                      : '—'}
                  </div>
                </div>

                <div className="sync-row-actions">
                  {nasReachable && (canPush || canPull) && (
                    <button
                      className="btn btn-sm"
                      disabled={loadingDiffId === album.id}
                      onClick={() => handlePreviewDiff(album)}
                    >
                      <Eye size={13} />
                      {loadingDiffId === album.id ? 'Checking...' : 'Dry-Run Diff'}
                    </button>
                  )}

                  {canPush && (
                    <button
                      className="btn btn-primary btn-sm"
                      disabled={busyAction !== null}
                      onClick={async () => {
                        await onPushAlbum(album.id);
                        setDiffs((prev) => {
                          const next = { ...prev };
                          delete next[album.id];
                          return next;
                        });
                      }}
                    >
                      <CloudUpload size={13} />
                      {busyAction === `push:${album.id}` ? 'Syncing...' : 'Push to NAS'}
                    </button>
                  )}

                  {canPull && (
                    <button
                      className="btn btn-primary btn-sm"
                      disabled={busyAction !== null}
                      onClick={async () => {
                        await onPullAlbum(album.id);
                        setDiffs((prev) => {
                          const next = { ...prev };
                          delete next[album.id];
                          return next;
                        });
                      }}
                    >
                      <CloudDownload size={13} />
                      {busyAction === `pull:${album.id}` ? 'Pulling...' : 'Pull to Mac'}
                    </button>
                  )}

                  {canOffload && confirmOffloadId !== album.id && (
                    <button
                      className="btn btn-sm"
                      disabled={busyAction !== null}
                      onClick={() => setConfirmOffloadId(album.id)}
                    >
                      <HardDrive size={13} />
                      Offload from Mac
                    </button>
                  )}

                  {canOffload && confirmOffloadId === album.id && (
                    <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
                      <button
                        className="btn btn-danger btn-sm"
                        disabled={busyAction !== null}
                        onClick={async () => {
                          setConfirmOffloadId(null);
                          await onOffloadAlbum(album.id);
                        }}
                      >
                        <ShieldCheck size={13} />
                        {busyAction === `offload:${album.id}`
                          ? 'Verifying...'
                          : 'Confirm Verify & Remove Mac Copy'}
                      </button>
                      <button
                        className="btn btn-ghost btn-sm"
                        onClick={() => setConfirmOffloadId(null)}
                      >
                        Cancel
                      </button>
                    </div>
                  )}
                </div>
              </div>

              {diff && (
                <div className="diff-drawer">
                  <div
                    style={{
                      display: 'flex',
                      alignItems: 'center',
                      justifyContent: 'space-between',
                      fontSize: 12,
                    }}
                  >
                    <span style={{ fontWeight: 600 }}>
                      Dry-Run Preview ({diff.direction === 'push' ? 'Mac → NAS' : 'NAS → Mac'}) —{' '}
                      {diff.totalChanges} file{diff.totalChanges === 1 ? '' : 's'} to transfer
                    </span>
                    <button
                      className="btn btn-ghost btn-sm"
                      onClick={() =>
                        setDiffs((prev) => {
                          const next = { ...prev };
                          delete next[album.id];
                          return next;
                        })
                      }
                    >
                      Close
                    </button>
                  </div>

                  {diff.items.length === 0 ? (
                    <div style={{ fontSize: 12, color: 'var(--status-synced)' }}>
                      No file differences detected.
                    </div>
                  ) : (
                    <div>
                      {diff.items.map((item) => (
                        <div key={`${item.itemizeCode}-${item.relativePath}`} className="diff-item">
                          <span>{item.relativePath}</span>
                          <span
                            style={{
                              color:
                                item.action === 'upload'
                                  ? 'var(--status-local)'
                                  : item.action === 'update'
                                    ? 'var(--accent)'
                                    : item.action === 'download'
                                      ? 'var(--status-synced)'
                                      : 'var(--status-danger)',
                            }}
                          >
                            {item.action.toUpperCase()} ({item.itemizeCode})
                          </span>
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              )}
            </div>
          );
        })}
      </div>
    </div>
  );
}
