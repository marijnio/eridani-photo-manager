import { useCallback, useEffect, useState } from 'react';
import {
  Check,
  ChevronDown,
  ChevronUp,
  CloudDownload,
  CloudUpload,
  Eye,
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
  nasReachable: boolean;
  nasError?: string;
  liveJobs: LiveJobState[];
  onCancelJob: (jobId: string) => void;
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
  liveJobs,
  onCancelJob,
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
          const activeJob = liveJobs.find(
            (j) =>
              j.albumId === album.id &&
              j.status === 'running' &&
              (j.kind === 'sync_push' || j.kind === 'sync_pull' || j.kind === 'sync_offload'),
          );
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
                        loadHistory();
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
                        loadHistory();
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
                          loadHistory();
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
                      Dry-Run Preview ({diff.direction === 'push' ? 'Mac → NAS' : 'NAS → Mac'}) —{' '}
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
                      : 'OFFLOAD';
                return (
                  <div key={job.jobId} className="sync-history-row">
                    <div
                      className="sync-history-row-main"
                      onClick={() => setExpandedJobId(isExpanded ? null : job.jobId)}
                    >
                      <div style={{ display: 'flex', alignItems: 'center', gap: 8, minWidth: 0 }}>
                        <span className={`live-job-log-action act-${job.action === 'push' ? 'upload' : job.action === 'pull' ? 'download' : 'delete'}`}>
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
                                ? 'badge-nas_unreachable'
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
