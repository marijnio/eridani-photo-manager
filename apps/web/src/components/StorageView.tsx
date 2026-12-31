import { useCallback, useEffect, useMemo, useState } from 'react';
import {
  CheckSquare,
  HardDrive,
  RefreshCw,
  ShieldCheck,
  Square,
  Trash2,
} from 'lucide-react';
import { ReclaimableAlbumEntry, StorageOverview } from '@eridani/shared';
import { api, resolveMediaUrl } from '../api/client';
import { formatBytes } from '../utils/format';
import { SyncBadge } from './AlbumGrid';

interface StorageViewProps {
  cloudLabel: string;
  onOpenAlbum: (albumId: string) => void;
  onRefreshArchive: () => Promise<void>;
  onNotify: (msg: string, kind?: 'success' | 'error') => void;
}

export function StorageView({
  cloudLabel,
  onOpenAlbum,
  onRefreshArchive,
  onNotify,
}: StorageViewProps) {
  const [overview, setOverview] = useState<StorageOverview | null>(null);
  const [loading, setLoading] = useState(true);
  const [filterMode, setFilterMode] = useState<'reclaimable' | 'all'>('reclaimable');
  const [sortBy, setSortBy] = useState<'size' | 'age'>('size');
  const [selectedIds, setSelectedIds] = useState<Set<string>>(new Set());
  const [confirmMode, setConfirmMode] = useState<'batch' | string | null>(null);
  const [busy, setBusy] = useState(false);
  const [clearingCache, setClearingCache] = useState(false);

  const loadOverview = useCallback(async () => {
    setLoading(true);
    try {
      const data = await api.getStorageOverview();
      setOverview(data);
      setSelectedIds((prev) => {
        const valid = new Set(
          data.reclaimableAlbums.filter((a) => a.safeToOffload).map((a) => a.albumId),
        );
        return new Set(Array.from(prev).filter((id) => valid.has(id)));
      });
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to load storage overview', 'error');
    } finally {
      setLoading(false);
    }
  }, [onNotify]);

  useEffect(() => {
    loadOverview();
  }, [loadOverview]);

  const visibleAlbums = useMemo(() => {
    if (!overview) return [];
    const filtered = overview.reclaimableAlbums.filter((a) =>
      filterMode === 'reclaimable' ? a.safeToOffload : true,
    );
    return filtered.slice().sort((a, b) => {
      if (sortBy === 'age') {
        return b.ageDays - a.ageDays || b.localBytes - a.localBytes;
      }
      return b.localBytes - a.localBytes;
    });
  }, [overview, filterMode, sortBy]);

  const selectedBytes = useMemo(() => {
    if (!overview) return 0;
    return overview.reclaimableAlbums
      .filter((a) => selectedIds.has(a.albumId))
      .reduce((sum, a) => sum + a.localBytes, 0);
  }, [overview, selectedIds]);

  const toggleSelect = (entry: ReclaimableAlbumEntry) => {
    if (!entry.safeToOffload) return;
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (next.has(entry.albumId)) {
        next.delete(entry.albumId);
      } else {
        next.add(entry.albumId);
      }
      return next;
    });
  };

  const selectAllSafe = () => {
    if (!overview) return;
    const safeIds = overview.reclaimableAlbums
      .filter((a) => a.safeToOffload)
      .map((a) => a.albumId);
    setSelectedIds(new Set(safeIds));
  };

  const handleClearPreviewCache = async () => {
    setClearingCache(true);
    try {
      const res = await api.clearPreviewCache();
      onNotify(
        `Cleared ${res.clearedFiles} cached preview file(s) (${formatBytes(res.freedBytes)}). Offline proxies preserved.`,
        'success',
      );
      await loadOverview();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to clear preview cache', 'error');
    } finally {
      setClearingCache(false);
    }
  };

  const runOffload = async (ids: string[]) => {
    if (ids.length === 0) return;
    setBusy(true);
    try {
      const res = await api.offloadAlbumsBatch(ids);
      if (res.succeededCount > 0) {
        onNotify(
          `Offloaded ${res.succeededCount} album(s), reclaimed ${formatBytes(res.totalReclaimedBytes)}. Offline proxies cached.`,
          res.failedCount > 0 ? 'error' : 'success',
        );
      } else {
        const firstErr = res.results.find((r) => r.status === 'failed')?.message;
        onNotify(firstErr || 'Offload failed.', 'error');
      }
      setConfirmMode(null);
      setSelectedIds(new Set());
      await Promise.all([loadOverview(), onRefreshArchive()]);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Batch offload failed', 'error');
    } finally {
      setBusy(false);
    }
  };

  if (loading && !overview) {
    return (
      <div className="empty-state">
        <h2>Calculating disk usage...</h2>
        <p>Measuring local SSD footprint, {cloudLabel} archive totals, and cache size.</p>
      </div>
    );
  }

  if (!overview) return null;

  const volUsedPct =
    overview.localVolumeTotalBytes && overview.localVolumeFreeBytes !== undefined
      ? Math.min(
          100,
          Math.max(
            0,
            Math.round(
              ((overview.localVolumeTotalBytes - overview.localVolumeFreeBytes) /
                overview.localVolumeTotalBytes) *
                100,
            ),
          ),
        )
      : null;

  const maxRootBytes = Math.max(
    1,
    ...overview.byRoot.map((r) => r.reclaimableBytes + (r.localBytes - r.reclaimableBytes) + r.offloadedBytes),
  );

  return (
    <div>
      <div className="summary-strip">
        <div className="summary-card">
          <div className="summary-label">Local SSD Used</div>
          <div className="summary-value">{formatBytes(overview.totalLocalBytes)}</div>
          <div style={{ fontSize: 11.5, color: 'var(--text-muted)', marginTop: 4 }}>
            {overview.localAlbumCount} local album(s)
            {overview.localVolumeFreeBytes !== undefined && (
              <> · {formatBytes(overview.localVolumeFreeBytes)} free</>
            )}
          </div>
          {volUsedPct !== null && (
            <div className="storage-meter" title={`Local volume ${volUsedPct}% used`}>
              <div className="storage-meter-fill local" style={{ width: `${volUsedPct}%` }} />
            </div>
          )}
        </div>

        <div className="summary-card">
          <div className="summary-label">Safely Reclaimable</div>
          <div className="summary-value" style={{ color: 'var(--status-synced)' }}>
            {formatBytes(overview.reclaimableBytes)}
          </div>
          <div style={{ fontSize: 11.5, color: 'var(--text-muted)', marginTop: 4 }}>
            {overview.syncedLocalAlbumCount} synced album(s) ready to offload
          </div>
        </div>

        <div className="summary-card">
          <div className="summary-label">Offloaded in {cloudLabel}</div>
          <div className="summary-value">{formatBytes(overview.offloadedBytes)}</div>
          <div style={{ fontSize: 11.5, color: 'var(--text-muted)', marginTop: 4 }}>
            {overview.offloadedAlbumCount} cloud-only album(s)
          </div>
        </div>

        <div className="summary-card">
          <div className="summary-label">Local Cache</div>
          <div className="summary-value">{formatBytes(overview.cacheBytes)}</div>
          <div style={{ fontSize: 11.5, color: 'var(--text-muted)', marginTop: 4 }}>
            Previews: {formatBytes(overview.thumbsCacheBytes ?? 0)} · Proxies &amp; DB:{' '}
            {formatBytes(Math.max(0, overview.cacheBytes - (overview.thumbsCacheBytes ?? 0)))}
          </div>
          <div style={{ marginTop: 8 }}>
            <button
              id="btn-clear-preview-cache"
              type="button"
              className="btn btn-sm"
              disabled={clearingCache || (overview.thumbsCacheBytes ?? 0) === 0}
              onClick={handleClearPreviewCache}
              title="Delete disposable thumbnail and preview WebP files while preserving offline cloud proxies"
            >
              <Trash2 size={12} />
              {clearingCache ? 'Clearing…' : 'Clear Preview Cache'}
            </button>
          </div>
        </div>
      </div>

      {overview.byRoot.length > 0 && (
        <section className="panel-card" style={{ marginBottom: 18 }}>
          <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: 14 }}>
            <div>
              <h2 style={{ margin: 0 }}>Storage by Library Root</h2>
              <div style={{ fontSize: 12, color: 'var(--text-muted)', marginTop: 2 }}>
                Compare reclaimable synced data, local-only shoots, and offloaded cold storage
              </div>
            </div>
            <div className="storage-legend">
              <span><i className="dot reclaimable" /> Reclaimable</span>
              <span><i className="dot local-only" /> Local Only / Pending</span>
              <span><i className="dot offloaded" /> Offloaded</span>
            </div>
          </div>

          <div className="storage-root-list">
            {overview.byRoot.map((root) => {
              const localPending = Math.max(0, root.localBytes - root.reclaimableBytes);
              const total = root.reclaimableBytes + localPending + root.offloadedBytes;
              const recPct = (root.reclaimableBytes / maxRootBytes) * 100;
              const locPct = (localPending / maxRootBytes) * 100;
              const offPct = (root.offloadedBytes / maxRootBytes) * 100;
              return (
                <div key={root.rootId} className="storage-root-row">
                  <div className="storage-root-meta">
                    <span style={{ fontWeight: 500 }}>{root.rootLabel}</span>
                    <span className="mono" style={{ fontSize: 12, color: 'var(--text-muted)' }}>
                      {root.albumCount} albums · {formatBytes(total)}
                    </span>
                  </div>
                  <div className="storage-stacked-bar">
                    {recPct > 0 && (
                      <div
                        className="seg reclaimable"
                        style={{ width: `${Math.max(1, recPct)}%` }}
                        title={`Reclaimable: ${formatBytes(root.reclaimableBytes)}`}
                      />
                    )}
                    {locPct > 0 && (
                      <div
                        className="seg local-only"
                        style={{ width: `${Math.max(1, locPct)}%` }}
                        title={`Local only / pending: ${formatBytes(localPending)}`}
                      />
                    )}
                    {offPct > 0 && (
                      <div
                        className="seg offloaded"
                        style={{ width: `${Math.max(1, offPct)}%` }}
                        title={`Offloaded: ${formatBytes(root.offloadedBytes)}`}
                      />
                    )}
                  </div>
                </div>
              );
            })}
          </div>
        </section>
      )}

      <div className="filter-bar">
        <div style={{ display: 'flex', gap: 10, alignItems: 'center', flexWrap: 'wrap' }}>
          <div className="segmented">
            <button
              className={filterMode === 'reclaimable' ? 'active' : ''}
              onClick={() => setFilterMode('reclaimable')}
            >
              Safe to Offload ({overview.syncedLocalAlbumCount})
            </button>
            <button
              className={filterMode === 'all' ? 'active' : ''}
              onClick={() => setFilterMode('all')}
            >
              All Local ({overview.localAlbumCount})
            </button>
          </div>

          <select
            className="input"
            style={{ width: 'auto', padding: '6px 10px', fontSize: 12.5 }}
            value={sortBy}
            onChange={(e) => setSortBy(e.target.value as 'size' | 'age')}
            aria-label="Sort local albums"
          >
            <option value="size">Largest first</option>
            <option value="age">Oldest first</option>
          </select>
        </div>

        <div style={{ display: 'flex', gap: 8, alignItems: 'center', flexWrap: 'wrap' }}>
          {overview.syncedLocalAlbumCount > 0 && (
            <button className="btn btn-sm" onClick={selectAllSafe} disabled={busy}>
              Select All Safe
            </button>
          )}
          <button className="btn btn-sm" onClick={loadOverview} disabled={busy || loading}>
            <RefreshCw size={13} />
            Refresh
          </button>
          {selectedIds.size > 0 && (
            <button
              className="btn btn-primary btn-sm"
              disabled={busy}
              onClick={() => setConfirmMode('batch')}
            >
              <Trash2 size={13} />
              Verify &amp; Offload ({selectedIds.size} · {formatBytes(selectedBytes)})
            </button>
          )}
        </div>
      </div>

      {confirmMode === 'batch' && (
        <div className="panel-card storage-confirm-box">
          <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
            <ShieldCheck size={18} style={{ color: 'var(--status-synced)', flexShrink: 0 }} />
            <div style={{ fontSize: 13 }}>
              Offload <strong>{selectedIds.size}</strong> album(s) to free{' '}
              <strong>{formatBytes(selectedBytes)}</strong>? Each album is checksum-verified against{' '}
              {cloudLabel} and its offline photo proxies &amp; EXIF/XMP metadata are cached locally
              before deletion.
            </div>
          </div>
          <div style={{ display: 'flex', gap: 8 }}>
            <button className="btn btn-sm" onClick={() => setConfirmMode(null)} disabled={busy}>
              Cancel
            </button>
            <button
              className="btn btn-danger btn-sm"
              disabled={busy}
              onClick={() => runOffload(Array.from(selectedIds))}
            >
              {busy ? 'Verifying & Offloading…' : 'Confirm Offload'}
            </button>
          </div>
        </div>
      )}

      {visibleAlbums.length === 0 ? (
        <div className="empty-state">
          <HardDrive size={26} style={{ opacity: 0.5, marginBottom: 8 }} />
          <h2>No matching local albums</h2>
          <p>
            {filterMode === 'reclaimable'
              ? `No synced local albums are waiting to be offloaded. Sync pending shoots to ${cloudLabel} first.`
              : 'All albums are currently offloaded to cold storage.'}
          </p>
        </div>
      ) : (
        <div className="storage-album-list">
          {visibleAlbums.map((entry) => {
            const isSelected = selectedIds.has(entry.albumId);
            const cover = resolveMediaUrl(entry.coverThumbnail);
            return (
              <div key={entry.albumId} className={`storage-album-row ${isSelected ? 'selected' : ''}`}>
                <button
                  type="button"
                  className="storage-check-btn"
                  disabled={!entry.safeToOffload}
                  onClick={() => toggleSelect(entry)}
                  aria-label={`Select ${entry.title}`}
                >
                  {isSelected ? <CheckSquare size={16} /> : <Square size={16} />}
                </button>

                <div className="storage-thumb" onClick={() => onOpenAlbum(entry.albumId)}>
                  {cover ? <img src={cover} alt={entry.title} /> : <HardDrive size={16} />}
                </div>

                <div className="storage-album-info">
                  <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                    <button
                      type="button"
                      className="btn-ghost"
                      style={{ border: 'none', padding: 0, fontWeight: 600, fontSize: 14, color: 'var(--text-primary)' }}
                      onClick={() => onOpenAlbum(entry.albumId)}
                    >
                      {entry.title}
                    </button>
                    <SyncBadge status={entry.syncStatus} />
                    <span className="root-chip">{entry.rootLabel}</span>
                  </div>
                  <div className="mono" style={{ fontSize: 11.5, color: 'var(--text-muted)' }}>
                    {entry.photoCount} shots · {entry.rawCount} RAW
                    {entry.videoCount > 0 ? ` · ${entry.videoCount} video` : ''} · {entry.ageDays}d old
                  </div>
                </div>

                <div className="storage-album-size mono">{formatBytes(entry.localBytes)}</div>

                <div style={{ display: 'flex', gap: 6, alignItems: 'center' }}>
                  {confirmMode === entry.albumId ? (
                    <>
                      <button
                        className="btn btn-sm"
                        onClick={() => setConfirmMode(null)}
                        disabled={busy}
                      >
                        Cancel
                      </button>
                      <button
                        className="btn btn-danger btn-sm"
                        disabled={busy}
                        onClick={() => runOffload([entry.albumId])}
                      >
                        {busy ? 'Offloading…' : 'Confirm'}
                      </button>
                    </>
                  ) : (
                    <button
                      className="btn btn-sm"
                      disabled={!entry.safeToOffload || busy}
                      title={
                        entry.safeToOffload
                          ? 'Verify checksums, cache offline proxies, and remove local copy'
                          : 'Sync this album cleanly before offloading'
                      }
                      onClick={() => setConfirmMode(entry.albumId)}
                    >
                      <HardDrive size={13} />
                      Verify &amp; Offload
                    </button>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
