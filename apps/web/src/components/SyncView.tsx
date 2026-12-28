import { useCallback, useEffect, useMemo, useState } from 'react';
import {
  AlertTriangle,
  Check,
  ChevronDown,
  ChevronUp,
  CloudDownload,
  CloudUpload,
  Eye,
  GitCompareArrows,
  HardDrive,
  History,
  RefreshCw,
  ShieldCheck,
  X,
} from 'lucide-react';
import { AlbumSummary, LiveJobState, SyncDiffResult, SyncJobResult } from '@eridani/shared';
import { api } from '../api/client';
import { formatBytes, formatDuration, formatEta, formatSpeed, formatTimeShort } from '../utils/format';
import { SyncBadge } from './AlbumGrid';

interface SyncViewProps {
  albums: AlbumSummary[];
  cloudReachable: boolean;
  cloudError?: string;
  cloudLabel: string;
  liveJobs: LiveJobState[];
  onCancelJob: (jobId: string) => void;
  onRefresh: () => Promise<void>;
  onPushAlbum: (albumId: string) => Promise<void>;
  onPullAlbum: (albumId: string) => Promise<void>;
  onOffloadAlbum: (albumId: string) => Promise<void>;
  onCompareAlbum: (albumId: string, albumTitle?: string) => void;
  onOpenAlbum: (albumId: string) => void;
  busyAction: string | null;
  onNotify: (msg: string, kind?: 'success' | 'error') => void;
}

export function SyncView({
  albums,
  cloudReachable,
  cloudError,
  cloudLabel,
  liveJobs,
  onCancelJob,
  onRefresh,
  onPushAlbum,
  onPullAlbum,
  onOffloadAlbum,
  onCompareAlbum,
  onOpenAlbum,
  busyAction,
  onNotify,
}: SyncViewProps) {
  const [diffs, setDiffs] = useState<Record<string, SyncDiffResult>>({});
  const [loadingDiffId, setLoadingDiffId] = useState<string | null>(null);
  const [confirmOffloadId, setConfirmOffloadId] = useState<string | null>(null);
  const [statusFilter, setStatusFilter] = useState<'all' | 'conflict' | 'local' | 'cloud' | 'synced'>('all');

  const [historyOpen, setHistoryOpen] = useState(false);
  const [recentJobs, setRecentJobs] = useState<SyncJobResult[]>([]);
  const [expandedJobId, setExpandedJobId] = useState<string | null>(null);

  const loadHistory = useCallback(async () => {
    try {
      const res = await api.listSyncJobs();
      setRecentJobs(res.jobs);
    } catch {
      // Silent history refresh error
    }
  }, []);

  useEffect(() => {
    loadHistory();
  }, [loadHistory, busyAction]);

  const conflictCount = albums.filter((a) => a.syncStatus === 'conflict').length;
  const localPendingCount = albums.filter(
    (a) => a.syncStatus === 'local_only' || a.syncStatus === 'local_ahead',
  ).length;
  const cloudAheadCount = albums.filter((a) => a.syncStatus === 'cloud_ahead').length;
  const syncedCount = albums.filter((a) => a.syncStatus === 'synced').length;
  const cloudOnlyCount = albums.filter((a) => a.syncStatus === 'cloud_only').length;

  const visibleAlbums = useMemo(() => {
    const filtered = albums.filter((a) => {
      if (statusFilter === 'conflict') return a.syncStatus === 'conflict';
      if (statusFilter === 'local')
        return a.syncStatus === 'local_only' || a.syncStatus === 'local_ahead';
      if (statusFilter === 'cloud')
        return a.syncStatus === 'cloud_ahead' || a.syncStatus === 'cloud_only';
      if (statusFilter === 'synced') return a.syncStatus === 'synced';
      return true;
    });
    return filtered.slice().sort((a, b) => {
      const rank = (s: typeof a.syncStatus) =>
        s === 'conflict'
          ? 0
          : s === 'cloud_ahead'
            ? 1
            : s === 'local_ahead'
              ? 2
              : s === 'local_only'
                ? 3
                : s === 'synced'
                  ? 4
                  : 5;
      return rank(a.syncStatus) - rank(b.syncStatus);
    });
  }, [albums, statusFilter]);

  const handlePreviewDiff = async (album: AlbumSummary) => {
    const direction =
      album.syncStatus === 'cloud_only' || album.syncStatus === 'cloud_ahead' ? 'pull' : 'push';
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
      <div className="summary-strip" style={{ gridTemplateColumns: 'repeat(5, minmax(0, 1fr))' }}>
        <button
          type="button"
          className={`stat-tile stat-tile-btn ${statusFilter === 'conflict' ? 'active' : ''}`}
          onClick={() => setStatusFilter(statusFilter === 'conflict' ? 'all' : 'conflict')}
        >
          <span className="stat-label">Conflicts</span>
          <span
            className="stat-value"
            style={{ color: conflictCount > 0 ? 'var(--status-danger)' : 'var(--text-secondary)' }}
          >
            {conflictCount}
          </span>
        </button>
        <button
          type="button"
          className={`stat-tile stat-tile-btn ${statusFilter === 'local' ? 'active' : ''}`}
          onClick={() => setStatusFilter(statusFilter === 'local' ? 'all' : 'local')}
        >
          <span className="stat-label">Local Ahead / Only</span>
          <span className="stat-value" style={{ color: 'var(--status-local)' }}>
            {localPendingCount}
          </span>
        </button>
        <button
          type="button"
          className={`stat-tile stat-tile-btn ${statusFilter === 'cloud' ? 'active' : ''}`}
          onClick={() => setStatusFilter(statusFilter === 'cloud' ? 'all' : 'cloud')}
        >
          <span className="stat-label">Cloud Ahead / Only</span>
          <span className="stat-value" style={{ color: 'var(--status-pending)' }}>
            {cloudAheadCount}
            {cloudOnlyCount > 0 && (
              <span style={{ fontSize: 13, color: 'var(--text-muted)', marginLeft: 6 }}>
                +{cloudOnlyCount}
              </span>
            )}
          </span>
        </button>
        <button
          type="button"
          className={`stat-tile stat-tile-btn ${statusFilter === 'synced' ? 'active' : ''}`}
          onClick={() => setStatusFilter(statusFilter === 'synced' ? 'all' : 'synced')}
        >
          <span className="stat-label">Synced (Local + Cloud)</span>
          <span className="stat-value" style={{ color: 'var(--status-synced)' }}>
            {syncedCount}
          </span>
        </button>
        <button
          type="button"
          className={`stat-tile stat-tile-btn ${statusFilter === 'all' ? 'active' : ''}`}
          onClick={() => setStatusFilter('all')}
        >
          <span className="stat-label">Total Albums</span>
          <span className="stat-value">{albums.length}</span>
        </button>
      </div>

      {!cloudReachable && (
        <div
          className="panel-card"
          style={{ marginBottom: 18, borderColor: 'rgba(217, 107, 107, 0.35)' }}
        >
          <div style={{ fontWeight: 600, color: 'var(--status-danger)' }}>
            {cloudLabel} is currently unreachable
          </div>
          <div style={{ fontSize: 13, color: 'var(--text-secondary)' }}>
            {cloudError || 'Check your SSH connection or synced folder in Settings.'}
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
          verification before offloading local copies.
        </div>
        <button className="btn btn-sm" onClick={() => onRefresh()}>
          <RefreshCw size={14} />
          Refresh Status
        </button>
      </div>

      <div className="sync-list">
        {visibleAlbums.map((album) => {
          const diff = diffs[album.id];
          const activeJob = liveJobs.find(
            (j) =>
              j.albumId === album.id &&
              j.status === 'running' &&
              (j.kind === 'sync_push' ||
                j.kind === 'sync_pull' ||
                j.kind === 'sync_offload' ||
                j.kind === 'sync_resolve'),
          );
          const isConflict = album.syncStatus === 'conflict';
          const canPush =
            cloudReachable &&
            (album.syncStatus === 'local_only' || album.syncStatus === 'local_ahead');
          const canPull =
            cloudReachable &&
            (album.syncStatus === 'cloud_only' || album.syncStatus === 'cloud_ahead');
          const canCompare = cloudReachable && album.hasLocal && album.hasCloud;
          const canOffload = cloudReachable && album.syncStatus === 'synced' && album.hasLocal;
          const bd = album.syncBreakdown;
          const localDelta = (bd?.localOnlyFiles ?? 0) + (bd?.localModifiedFiles ?? 0);
          const cloudDelta = (bd?.cloudOnlyFiles ?? 0) + (bd?.cloudModifiedFiles ?? 0);
          const deletedDelta = (bd?.localDeletedFiles ?? 0) + (bd?.cloudDeletedFiles ?? 0);

          return (
            <div key={album.id} className={`sync-row ${isConflict ? 'is-conflict' : ''}`}>
              <div className="sync-row-main">
                <div className="sync-row-info">
                  <div style={{ display: 'flex', alignItems: 'center', gap: 9, flexWrap: 'wrap' }}>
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
                    {bd && localDelta > 0 && (
                      <span className="delta-chip local mono">↑ {localDelta} local</span>
                    )}
                    {bd && cloudDelta > 0 && (
                      <span className="delta-chip cloud mono">↓ {cloudDelta} cloud</span>
                    )}
                    {bd && bd.conflictFiles > 0 && (
                      <span className="delta-chip conflict mono">
                        <AlertTriangle size={11} /> {bd.conflictFiles} conflict
                      </span>
                    )}
                    {bd && deletedDelta > 0 && (
                      <span className="delta-chip deleted mono">✕ {deletedDelta} deleted</span>
                    )}
                  </div>
                  <div className="mono" style={{ fontSize: 12, color: 'var(--text-muted)' }}>
                    {album.id} · Local:{' '}
                    {album.hasLocal
                      ? `${album.localFileCount} files (${formatBytes(album.localBytes)})`
                      : '—'}{' '}
                    · Cloud:{' '}
                    {album.hasCloud
                      ? `${album.cloudFileCount} files (${formatBytes(album.cloudBytes)})`
                      : '—'}
                  </div>
                </div>

                <div className="sync-row-actions">
                  {canCompare && !isConflict && (
                    <button
                      className="btn btn-sm"
                      onClick={() => onCompareAlbum(album.id, album.title)}
                    >
                      <GitCompareArrows size={13} />
                      Compare
                    </button>
                  )}

                  {isConflict && (
                    <button
                      className="btn btn-danger btn-sm"
                      onClick={() => onCompareAlbum(album.id, album.title)}
                    >
                      <GitCompareArrows size={13} />
                      Compare &amp; Resolve
                    </button>
                  )}

                  {cloudReachable && !canCompare && (canPush || canPull) && (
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
                        loadHistory();
                      }}
                    >
                      <CloudUpload size={13} />
                      {busyAction === `push:${album.id}` ? 'Syncing...' : 'Push to Cloud'}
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
                        loadHistory();
                      }}
                    >
                      <CloudDownload size={13} />
                      {busyAction === `pull:${album.id}` ? 'Pulling...' : 'Pull to Local'}
                    </button>
                  )}

                  {canOffload && confirmOffloadId !== album.id && (
                    <button
                      className="btn btn-sm"
                      disabled={busyAction !== null}
                      onClick={() => setConfirmOffloadId(album.id)}
                    >
                      <HardDrive size={13} />
                      Offload Local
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
                          loadHistory();
                        }}
                      >
                        <ShieldCheck size={13} />
                        {busyAction === `offload:${album.id}`
                          ? 'Verifying...'
                          : 'Confirm Verify & Remove Local Copy'}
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

              {activeJob && (
                <div className="sync-inline-progress">
                  <div className="sync-inline-top">
                    <span className="sync-inline-msg">{activeJob.message}</span>
                    <div className="sync-inline-meta mono">
                      <span>{activeJob.indeterminate ? '…' : `${Math.round(activeJob.percent)}%`}</span>
                      {activeJob.total > 0 && (
                        <span>
                          {activeJob.completed} / {activeJob.total} files
                        </span>
                      )}
                      {activeJob.bytesTotal && activeJob.bytesTotal > 0 ? (
                        <span>
                          {formatBytes(activeJob.bytesTransferred ?? 0)} /{' '}
                          {formatBytes(activeJob.bytesTotal)}
                        </span>
                      ) : null}
                      {formatSpeed(activeJob.speedBps) && (
                        <span style={{ color: 'var(--accent)' }}>
                          {formatSpeed(activeJob.speedBps)}
                        </span>
                      )}
                      {formatEta(activeJob.etaSeconds) && (
                        <span>{formatEta(activeJob.etaSeconds)}</span>
                      )}
                      <button
                        className="btn btn-ghost btn-sm"
                        style={{ padding: '2px 6px', fontSize: 11 }}
                        onClick={() => onCancelJob(activeJob.jobId)}
                      >
                        <X size={11} />
                        Cancel
                      </button>
                    </div>
                  </div>
                  <div className="live-job-track-full" style={{ height: 5 }}>
                    <div
                      className={`live-job-fill ${activeJob.indeterminate ? 'indeterminate' : ''}`}
                      style={
                        !activeJob.indeterminate
                          ? { width: `${Math.max(0, Math.min(100, activeJob.percent))}%` }
                          : undefined
                      }
                    />
                  </div>
                  {activeJob.currentFile && (
                    <div className="mono sync-inline-file">
                      {activeJob.currentFile}
                      {activeJob.currentFilePercent !== undefined
                        ? ` (${activeJob.currentFilePercent}%)`
                        : ''}
                    </div>
                  )}
                </div>
              )}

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
                      Dry-Run Preview ({diff.direction === 'push' ? 'Local → Cloud' : 'Cloud → Local'}) —{' '}
                      {diff.totalChanges} file{diff.totalChanges === 1 ? '' : 's'}
                      {diff.totalBytes && diff.totalBytes > 0
                        ? ` · ${formatBytes(diff.totalBytes)}`
                        : ''}{' '}
                      to transfer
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
                      {diff.items.map((item) => {
                        const completedStatus = activeJob?.completedPaths[item.relativePath];
                        const isDone = completedStatus === 'done';
                        const isActive =
                          Boolean(activeJob) && activeJob?.currentFile === item.relativePath;

                        return (
                          <div
                            key={`${item.itemizeCode}-${item.relativePath}`}
                            className={`diff-item ${isDone ? 'is-done' : ''} ${
                              isActive ? 'is-active' : ''
                            }`}
                          >
                            <span className="diff-item-path">{item.relativePath}</span>
                            <span className="diff-item-right">
                              {item.sizeBytes !== undefined && item.sizeBytes > 0 && (
                                <span className="diff-item-size">
                                  {formatBytes(item.sizeBytes)}
                                </span>
                              )}
                              {activeJob ? (
                                isDone ? (
                                  <span
                                    style={{
                                      color: 'var(--status-synced)',
                                      display: 'inline-flex',
                                      alignItems: 'center',
                                      gap: 4,
                                      fontWeight: 600,
                                    }}
                                  >
                                    DONE <Check size={12} />
                                  </span>
                                ) : isActive ? (
                                  <span style={{ color: 'var(--accent)', fontWeight: 600 }}>
                                    TRANSFERRING {activeJob?.currentFilePercent ?? 0}%
                                  </span>
                                ) : (
                                  <span style={{ color: 'var(--text-muted)' }}>QUEUED</span>
                                )
                              ) : (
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
                              )}
                            </span>
                          </div>
                        );
                      })}
                    </div>
                  )}
                </div>
              )}
            </div>
          );
        })}
      </div>

      {recentJobs.length > 0 && (
        <section className="sync-history-section">
          <button
            type="button"
            className="sync-history-toggle"
            onClick={() => setHistoryOpen((v) => !v)}
            aria-expanded={historyOpen}
          >
            <span style={{ display: 'inline-flex', alignItems: 'center', gap: 8 }}>
              <History size={15} color="var(--text-secondary)" />
              <span>Recent Transfers ({recentJobs.length})</span>
            </span>
            {historyOpen ? <ChevronUp size={15} /> : <ChevronDown size={15} />}
          </button>

          {historyOpen && (
            <div className="sync-history-list">
              {recentJobs.map((job) => {
                const isExpanded = expandedJobId === job.jobId;
                const actionLabel =
                  job.action === 'push'
                    ? 'PUSH'
                    : job.action === 'pull'
                      ? 'PULL'
                      : job.action === 'resolve'
                        ? 'RESOLVE'
                        : 'OFFLOAD';
                return (
                  <div key={job.jobId} className="sync-history-row">
                    <div
                      className="sync-history-row-main"
                      onClick={() => setExpandedJobId(isExpanded ? null : job.jobId)}
                    >
                      <div style={{ display: 'flex', alignItems: 'center', gap: 8, minWidth: 0 }}>
                        <span
                          className={`live-job-log-action act-${
                            job.action === 'push'
                              ? 'upload'
                              : job.action === 'pull'
                                ? 'download'
                                : job.action === 'resolve'
                                  ? 'update'
                                  : 'delete'
                          }`}
                        >
                          {actionLabel}
                        </span>
                        <span style={{ fontWeight: 500, fontSize: 13 }}>
                          {job.albumId.split('/').pop()}
                        </span>
                        <span
                          className={`badge ${
                            job.status === 'completed'
                              ? 'badge-synced'
                              : job.status === 'failed'
                                ? 'badge-cloud_unreachable'
                                : 'badge-out_of_sync'
                          }`}
                        >
                          {job.status}
                        </span>
                      </div>
                      <div className="mono sync-history-meta">
                        <span>{job.transferredCount} files</span>
                        {job.bytesTransferred > 0 && (
                          <span>{formatBytes(job.bytesTransferred)}</span>
                        )}
                        {job.averageSpeedBps ? (
                          <span>{formatSpeed(job.averageSpeedBps)}</span>
                        ) : null}
                        {job.durationMs !== undefined ? (
                          <span>{formatDuration(job.durationMs / 1000)}</span>
                        ) : null}
                        <span style={{ color: 'var(--text-muted)' }}>
                          {formatTimeShort(job.finishedAt ?? job.startedAt)}
                        </span>
                      </div>
                    </div>

                    {isExpanded && (
                      <div className="sync-history-detail mono">
                        <div style={{ marginBottom: 6, color: 'var(--text-secondary)' }}>
                          {job.message}
                        </div>
                        {job.output && (
                          <pre className="sync-history-pre">{job.output}</pre>
                        )}
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          )}
        </section>
      )}
    </div>
  );
}
