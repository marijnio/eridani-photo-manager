import { useMemo, useState } from 'react';
import {
  AlertTriangle,
  CheckCircle2,
  Folder,
  RefreshCw,
  Send,
  Trash2,
} from 'lucide-react';
import {
  AlbumPublishStatus,
  AlbumPublishSummary,
  PublishJobResult,
  PublishOverview,
  PublishSelectionMode,
  PublishTargetKind,
} from '@eridani/shared';
import { api, resolveMediaUrl } from '../api/client';
import { formatBytes, formatShortDate } from '../utils/format';

interface PublishViewProps {
  overview: PublishOverview | null;
  publishLabel: string;
  selectedProfileId?: string;
  onSelectProfile: (profileId: string) => void;
  onRefresh: () => Promise<void>;
  onOpenAlbum: (albumId: string) => void;
  onGoSettings: () => void;
  onNotify: (msg: string, kind?: 'success' | 'error') => void;
}

function targetKindLabel(kind: PublishTargetKind): string {
  switch (kind) {
    case 'immich':
      return 'Immich API';
    case 'folder_ssh':
      return 'SSH';
    case 'folder_local':
      return 'Folder';
  }
}

function publishStatusLabel(status: AlbumPublishStatus): string {
  switch (status) {
    case 'published':
      return 'Published';
    case 'stale':
      return 'Stale';
    case 'unpublished':
      return 'Ready';
    case 'needs_local_pull':
      return 'Pull required';
    case 'disabled':
      return 'Not published';
  }
}

function publishBadgeClass(status: AlbumPublishStatus): string {
  switch (status) {
    case 'published':
      return 'badge-synced';
    case 'stale':
      return 'badge-out_of_sync';
    case 'unpublished':
      return 'badge-local_only';
    case 'needs_local_pull':
      return 'badge-cloud_unreachable';
    case 'disabled':
      return 'badge-cloud_only';
  }
}

function filterSelectValue(album: AlbumPublishSummary): string {
  if (album.selectionMode === 'picks_only') return 'picks_only';
  if (album.selectionMode === 'min_rating') return `min_rating:${album.minRating}`;
  return 'all_non_rejected';
}

function parseFilterSelectValue(value: string): {
  selectionMode: PublishSelectionMode;
  minRating?: number;
} {
  if (value === 'picks_only') return { selectionMode: 'picks_only' };
  if (value.startsWith('min_rating:')) {
    return {
      selectionMode: 'min_rating',
      minRating: Number(value.split(':')[1]) || 3,
    };
  }
  return { selectionMode: 'all_non_rejected' };
}

export function PublishView({
  overview,
  publishLabel,
  selectedProfileId,
  onSelectProfile,
  onRefresh,
  onOpenAlbum,
  onGoSettings,
  onNotify,
}: PublishViewProps) {
  const [showPrivateRoots, setShowPrivateRoots] = useState(false);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [confirmUnpublishId, setConfirmUnpublishId] = useState<string | null>(null);
  const [lastJob, setLastJob] = useState<PublishJobResult | null>(null);

  const visibleAlbums = useMemo(() => {
    if (!overview) return [];
    return overview.albums.filter((a) => showPrivateRoots || a.rootPublishByDefault);
  }, [overview, showPrivateRoots]);

  if (!overview) {
    return (
      <div className="empty-state">
        <h2>Loading publish status...</h2>
        <p>Checking editor CLI availability and comparing album fingerprints.</p>
      </div>
    );
  }

  const publishedAlbumsCount = overview.albums.filter((a) => a.status === 'published').length;
  const pendingAlbums = overview.albums.filter(
    (a) => a.enabled && (a.status === 'unpublished' || a.status === 'stale'),
  );
  const totalPublishedJpegs = overview.albums.reduce((s, a) => s + a.publishedCount, 0);

  const activeProfileId = selectedProfileId ?? overview.activeProfileId;

  const handleToggleEnabled = async (album: AlbumPublishSummary) => {
    const nextEnabled = !album.enabled;
    setBusyId(`rule:${album.albumId}`);
    try {
      await api.updatePublishRule(album.albumId, { enabled: nextEnabled }, activeProfileId);
      await onRefresh();
      onNotify(
        nextEnabled
          ? `${album.title} enabled for ${publishLabel} publishing.`
          : `${album.title} removed from active publish queue.`,
        'success',
      );
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to update rule', 'error');
    } finally {
      setBusyId(null);
    }
  };

  const handleFilterChange = async (album: AlbumPublishSummary, rawValue: string) => {
    const parsed = parseFilterSelectValue(rawValue);
    setBusyId(`rule:${album.albumId}`);
    try {
      await api.updatePublishRule(album.albumId, parsed, activeProfileId);
      await onRefresh();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to update selection filter', 'error');
    } finally {
      setBusyId(null);
    }
  };

  const handlePublishAlbum = async (album: AlbumPublishSummary) => {
    setBusyId(`publish:${album.albumId}`);
    try {
      const job = await api.publishAlbum(album.albumId, activeProfileId);
      setLastJob(job);
      if (job.status === 'failed') {
        onNotify(job.message, 'error');
      } else {
        onNotify(job.message, 'success');
      }
      await onRefresh();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Publish failed', 'error');
    } finally {
      setBusyId(null);
    }
  };

  const handlePublishAll = async () => {
    setBusyId('all');
    try {
      const { jobs } = await api.publishAllPending(activeProfileId);
      if (jobs.length === 0) {
        onNotify('No pending or stale albums to publish.', 'success');
      } else {
        const failed = jobs.filter((j) => j.status === 'failed').length;
        setLastJob(jobs[0]);
        onNotify(
          failed > 0
            ? `Published ${jobs.length - failed}/${jobs.length} albums (${failed} failed).`
            : `Published ${jobs.length} album${jobs.length === 1 ? '' : 's'} to ${publishLabel}.`,
          failed > 0 ? 'error' : 'success',
        );
      }
      await onRefresh();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Batch publish failed', 'error');
    } finally {
      setBusyId(null);
    }
  };

  const handleUnpublish = async (album: AlbumPublishSummary) => {
    setConfirmUnpublishId(null);
    setBusyId(`unpublish:${album.albumId}`);
    try {
      const res = await api.unpublishAlbum(album.albumId, true, activeProfileId);
      setLastJob(null);
      onNotify(res.message, 'success');
      await onRefresh();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to unpublish album', 'error');
    } finally {
      setBusyId(null);
    }
  };

  const activeProfile = overview.profiles.find((p) => p.id === activeProfileId);
  const privacyLabel =
    activeProfile?.metadataPolicy === 'strip_gps'
      ? 'GPS stripped'
      : activeProfile?.metadataPolicy === 'strip_all'
        ? 'EXIF stripped'
        : null;

  return (
    <div>
      {overview.profiles.length > 0 && (
        <div
          style={{
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'space-between',
            gap: 10,
            marginBottom: 14,
            flexWrap: 'wrap',
          }}
        >
          <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
            <div className="segmented" role="tablist" aria-label="Publish profiles">
              {overview.profiles.map((p) => (
                <button
                  key={p.id}
                  role="tab"
                  aria-selected={p.id === activeProfileId}
                  className={p.id === activeProfileId ? 'active' : ''}
                  onClick={() => onSelectProfile(p.id)}
                >
                  {p.name} ({targetKindLabel(p.kind)})
                </button>
              ))}
            </div>
            {privacyLabel && (
              <span className="badge badge-synced" style={{ fontSize: 11 }}>
                {privacyLabel}
              </span>
            )}
          </div>
          <button className="btn btn-ghost btn-sm" onClick={onGoSettings}>
            Manage Profiles
          </button>
        </div>
      )}

      <div className="summary-strip">
        <div className="stat-tile">
          <span className="stat-label">Published Albums</span>
          <span className="stat-value" style={{ color: 'var(--status-synced)' }}>
            {publishedAlbumsCount}
          </span>
        </div>
        <div className="stat-tile">
          <span className="stat-label">Pending / Stale</span>
          <span className="stat-value" style={{ color: 'var(--status-pending)' }}>
            {pendingAlbums.length}
          </span>
        </div>
        <div className="stat-tile">
          <span className="stat-label">Published JPEGs</span>
          <span className="stat-value">{totalPublishedJpegs}</span>
        </div>
        <div className="stat-tile">
          <span className="stat-label">Renderer</span>
          <span
            className="stat-value"
            style={{
              fontSize: 15,
              paddingTop: 6,
              color: overview.editorCli.available ? 'var(--status-synced)' : 'var(--accent)',
            }}
          >
            {overview.editorCli.available
              ? `${overview.editorCli.editorName} CLI`
              : 'Fallback Preview'}
          </span>
        </div>
      </div>

      {!overview.targetConfigured && (
        <div
          className="panel-card"
          style={{
            marginBottom: 18,
            borderColor: 'rgba(217, 107, 107, 0.35)',
            flexDirection: 'row',
            alignItems: 'center',
            justifyContent: 'space-between',
            flexWrap: 'wrap',
          }}
        >
          <div>
            <div style={{ fontWeight: 600, color: 'var(--status-danger)' }}>
              {publishLabel} target folder is not configured
            </div>
            <div style={{ fontSize: 13, color: 'var(--text-secondary)' }}>
              Set your <span className="mono">Published/</span> path in Settings before publishing.
            </div>
          </div>
          <button className="btn btn-sm" onClick={onGoSettings}>
            Open Settings
          </button>
        </div>
      )}

      {lastJob && (
        <div
          className="panel-card"
          style={{
            marginBottom: 18,
            borderColor:
              lastJob.status === 'failed'
                ? 'rgba(217, 107, 107, 0.4)'
                : 'rgba(79, 184, 135, 0.38)',
            gap: 8,
          }}
        >
          <div style={{ display: 'flex', alignItems: 'center', gap: 8, fontWeight: 600 }}>
            {lastJob.status === 'failed' ? (
              <AlertTriangle size={15} color="var(--status-danger)" />
            ) : (
              <CheckCircle2 size={15} color="var(--status-synced)" />
            )}
            <span>{lastJob.message}</span>
          </div>
          <div className="mono" style={{ fontSize: 12, color: 'var(--text-muted)' }}>
            Target: {lastJob.targetPath} · Total published size: {formatBytes(lastJob.bytesPublished)}
          </div>
          {lastJob.warnings.length > 0 && (
            <div style={{ fontSize: 12, color: 'var(--accent)' }}>
              {lastJob.warnings.join(' ')}
            </div>
          )}
        </div>
      )}

      <div
        style={{
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'space-between',
          gap: 14,
          marginBottom: 16,
          flexWrap: 'wrap',
        }}
      >
        <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
          <div style={{ fontSize: 13, color: 'var(--text-secondary)' }}>
            One-way export to{' '}
            <span className="mono" style={{ color: 'var(--text-primary)' }}>
              {overview.targetPath || 'unconfigured target'}
            </span>
          </div>
          <label
            style={{
              display: 'inline-flex',
              alignItems: 'center',
              gap: 7,
              fontSize: 12.5,
              color: 'var(--text-muted)',
              cursor: 'pointer',
              alignSelf: 'flex-start',
            }}
          >
            <input
              id="toggle-show-private"
              type="checkbox"
              checked={showPrivateRoots}
              onChange={(e) => setShowPrivateRoots(e.target.checked)}
            />
            Show private roots (hidden by default)
          </label>
        </div>

        <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
          <button className="btn btn-sm" onClick={() => onRefresh()} disabled={busyId !== null}>
            <RefreshCw size={14} />
            Refresh
          </button>
          <button
            id="btn-publish-all"
            className="btn btn-primary btn-sm"
            disabled={!overview.targetConfigured || pendingAlbums.length === 0 || busyId !== null}
            onClick={handlePublishAll}
          >
            <Send size={14} />
            {busyId === 'all'
              ? 'Publishing...'
              : `Publish All Pending (${pendingAlbums.length})`}
          </button>
        </div>
      </div>

      {visibleAlbums.length === 0 ? (
        <div className="empty-state">
          <h2>No publishable albums found</h2>
          <p>
            Configure library roots in Settings, or toggle &ldquo;Show private roots&rdquo; above to
            include roots marked private by default.
          </p>
        </div>
      ) : (
        <div className="sync-list">
          {visibleAlbums.map((album) => {
            const isBusy =
              busyId === `publish:${album.albumId}` ||
              busyId === `unpublish:${album.albumId}` ||
              busyId === `rule:${album.albumId}` ||
              busyId === 'all';
            const canPublish =
              overview.targetConfigured &&
              album.canRenderLocally &&
              (album.toRenderCount > 0 || album.toRemoveCount > 0 || album.status === 'unpublished');
            const actionLabel =
              album.status === 'stale'
                ? 'Update'
                : album.status === 'published'
                  ? 'Up to Date'
                  : 'Publish';

            return (
              <div key={album.albumId} className="sync-row">
                <div className="sync-row-main">
                  <div style={{ display: 'flex', alignItems: 'center', gap: 14, minWidth: 260, flex: 1 }}>
                    <button
                      type="button"
                      className={`toggle-switch ${album.enabled ? 'on' : ''}`}
                      id={`toggle-publish-${album.folderName.replace(/[^a-zA-Z0-9]+/g, '-').toLowerCase()}`}
                      role="switch"
                      aria-checked={album.enabled}
                      aria-label={`Enable publishing for ${album.title}`}
                      disabled={isBusy}
                      onClick={() => handleToggleEnabled(album)}
                    >
                      <span className="toggle-thumb" />
                    </button>

                    <div className="publish-thumb" onClick={() => onOpenAlbum(album.albumId)}>
                      {album.coverThumbnail ? (
                        <img src={resolveMediaUrl(album.coverThumbnail)} alt={album.title} loading="lazy" />
                      ) : (
                        <Folder size={16} color="var(--text-muted)" />
                      )}
                    </div>

                    <div className="sync-row-info" style={{ minWidth: 0 }}>
                      <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                        <button
                          className="btn-ghost"
                          style={{
                            border: 'none',
                            padding: 0,
                            fontWeight: 600,
                            fontSize: 14.5,
                            color: 'var(--text-primary)',
                          }}
                          onClick={() => onOpenAlbum(album.albumId)}
                        >
                          {album.title}
                        </button>
                        <span className={`badge ${publishBadgeClass(album.status)}`}>
                          {publishStatusLabel(album.status)}
                        </span>
                        <span className="cat-tag">{album.rootLabel}</span>
                        {!album.rootPublishByDefault && (
                          <span style={{ fontSize: 11, color: 'var(--text-muted)' }}>
                            Private by default
                          </span>
                        )}
                      </div>

                      <div className="mono" style={{ fontSize: 12, color: 'var(--text-muted)' }}>
                        {album.datePrefix ?? album.year ?? album.rootLabel} · {album.eligibleCount} eligible
                        {album.editedCount > 0 ? ` · ${album.editedCount} edited` : ''}
                        {album.toRenderCount > 0 ? ` · ${album.toRenderCount} to render` : ''}
                        {album.toRemoveCount > 0 ? ` · ${album.toRemoveCount} to remove` : ''}
                        {album.lastPublishedAt
                          ? ` · Last: ${formatShortDate(album.lastPublishedAt)}`
                          : ''}
                      </div>
                    </div>
                  </div>

                  <div className="sync-row-actions">
                    <select
                      className="select"
                      aria-label={`Selection filter for ${album.title}`}
                      style={{ width: 'auto', minWidth: 148, padding: '5px 9px', fontSize: 12 }}
                      value={filterSelectValue(album)}
                      disabled={isBusy}
                      onChange={(e) => handleFilterChange(album, e.target.value)}
                    >
                      <option value="all_non_rejected">All non-rejected</option>
                      <option value="picks_only">Picks only</option>
                      <option value="min_rating:3">3★+</option>
                      <option value="min_rating:4">4★+</option>
                      <option value="min_rating:5">5★ only</option>
                    </select>

                    {album.enabled && (
                      <button
                        className={`btn btn-sm ${album.status !== 'published' ? 'btn-primary' : ''}`}
                        disabled={!canPublish || isBusy}
                        onClick={() => handlePublishAlbum(album)}
                      >
                        <Send size={13} />
                        {busyId === `publish:${album.albumId}` ? 'Publishing...' : actionLabel}
                      </button>
                    )}

                    {album.publishedCount > 0 && confirmUnpublishId !== album.albumId && (
                      <button
                        className="btn btn-ghost btn-sm"
                        disabled={isBusy}
                        onClick={() => setConfirmUnpublishId(album.albumId)}
                      >
                        <Trash2 size={13} />
                        Unpublish
                      </button>
                    )}

                    {album.publishedCount > 0 && confirmUnpublishId === album.albumId && (
                      <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
                        <button
                          className="btn btn-danger btn-sm"
                          disabled={isBusy}
                          onClick={() => handleUnpublish(album)}
                        >
                          Remove Published Copy
                        </button>
                        <button
                          className="btn btn-ghost btn-sm"
                          onClick={() => setConfirmUnpublishId(null)}
                        >
                          Cancel
                        </button>
                      </div>
                    )}
                  </div>
                </div>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
