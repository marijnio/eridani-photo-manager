import { useEffect, useMemo, useState } from 'react';
import {
  Camera,
  Check,
  FolderPlus,
  HardDrive,
  RefreshCw,
  Sparkles,
} from 'lucide-react';
import {
  IngestDevice,
  IngestResult,
  IngestScanResult,
  PHOTO_CATEGORIES,
  PhotoCategory,
} from '@eridani/shared';
import { api, resolveMediaUrl } from '../api/client';
import { formatBytes } from '../utils/format';

interface IngestViewProps {
  devices: IngestDevice[];
  onRefreshDevices: () => Promise<void>;
  onIngestComplete: (result: IngestResult) => void;
  onOpenAlbum: (albumId: string) => void;
  onNotify: (msg: string, kind?: 'success' | 'error') => void;
}

export function IngestView({
  devices,
  onRefreshDevices,
  onIngestComplete,
  onOpenAlbum,
  onNotify,
}: IngestViewProps) {
  const [selectedDeviceId, setSelectedDeviceId] = useState<string | null>(null);
  const [scan, setScan] = useState<IngestScanResult | null>(null);
  const [scanning, setScanning] = useState(false);
  const [selectedPhotoIds, setSelectedPhotoIds] = useState<Set<string>>(new Set());

  const [category, setCategory] = useState<PhotoCategory>('Personal');
  const [albumName, setAlbumName] = useState('');
  const [datePrefix, setDatePrefix] = useState('');
  const [skipAlreadyImported, setSkipAlreadyImported] = useState(true);
  const [ingesting, setIngesting] = useState(false);
  const [lastResult, setLastResult] = useState<IngestResult | null>(null);

  useEffect(() => {
    if (!selectedDeviceId && devices.length > 0) {
      setSelectedDeviceId(devices[0].id);
    }
  }, [devices, selectedDeviceId]);

  useEffect(() => {
    if (!selectedDeviceId) {
      setScan(null);
      return;
    }
    let cancelled = false;
    setScanning(true);
    setLastResult(null);
    api
      .scanDevice(selectedDeviceId)
      .then((res) => {
        if (cancelled) return;
        setScan(res);
        // Auto-select all non-imported photos from the most recent shoot date with new shots
        const firstNewGroup = res.groups.find((g) => g.newCount > 0) ?? res.groups[0];
        if (firstNewGroup) {
          const ids = firstNewGroup.photos
            .filter((p) => !p.alreadyImported)
            .map((p) => p.id);
          setSelectedPhotoIds(new Set(ids));
          setDatePrefix(firstNewGroup.dateCompact);
        } else {
          setSelectedPhotoIds(new Set());
        }
      })
      .catch((err) => {
        if (!cancelled) onNotify(err instanceof Error ? err.message : 'Scan failed', 'error');
      })
      .finally(() => {
        if (!cancelled) setScanning(false);
      });

    return () => {
      cancelled = true;
    };
  }, [selectedDeviceId]);

  const allPhotos = useMemo(() => {
    if (!scan) return [];
    return scan.groups.flatMap((g) => g.photos);
  }, [scan]);

  const selectedPhotos = useMemo(
    () => allPhotos.filter((p) => selectedPhotoIds.has(p.id)),
    [allPhotos, selectedPhotoIds],
  );

  const selectedBytes = useMemo(
    () => selectedPhotos.reduce((s, p) => s + p.totalBytes, 0),
    [selectedPhotos],
  );

  const effectiveYear = useMemo(() => {
    const m = datePrefix.match(/^(\d{4})/);
    if (m) return m[1];
    return String(new Date().getFullYear());
  }, [datePrefix]);

  const effectiveFolderName = useMemo(() => {
    const cleanTitle = albumName.trim() || 'New Shoot';
    return datePrefix.trim() ? `${datePrefix.trim()} ${cleanTitle}` : cleanTitle;
  }, [datePrefix, albumName]);

  const togglePhoto = (id: string) => {
    setSelectedPhotoIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const selectGroup = (groupDateCompact: string, photoIds: string[]) => {
    setSelectedPhotoIds(new Set(photoIds));
    setDatePrefix(groupDateCompact);
  };

  const handleImport = async () => {
    if (!selectedDeviceId || selectedPhotoIds.size === 0) return;
    setIngesting(true);
    try {
      const result = await api.runIngest({
        deviceId: selectedDeviceId,
        photoIds: Array.from(selectedPhotoIds),
        category,
        year: effectiveYear,
        albumFolderName: effectiveFolderName,
        skipAlreadyImported,
      });
      setLastResult(result);
      onIngestComplete(result);
      onNotify(
        `Imported ${result.copiedPhotos} photo(s) (${result.copiedFiles} files) to ${result.albumId}`,
        'success',
      );
      // Re-scan device so imported badges update immediately
      const refreshed = await api.scanDevice(selectedDeviceId);
      setScan(refreshed);
      setSelectedPhotoIds(new Set());
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Ingest failed', 'error');
    } finally {
      setIngesting(false);
    }
  };

  return (
    <div>
      <div
        style={{
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'space-between',
          marginBottom: 14,
          gap: 12,
        }}
      >
        <div style={{ fontSize: 13, color: 'var(--text-secondary)' }}>
          Connected SD cards, cameras, and configured ingest folders
        </div>
        <button id="btn-refresh-devices" className="btn btn-sm" onClick={() => onRefreshDevices()}>
          <RefreshCw size={14} />
          Rescan Devices
        </button>
      </div>

      {devices.length === 0 ? (
        <div className="empty-state">
          <h2>No camera or SD card detected</h2>
          <p>
            Insert an SD card (automatically detected in <span className="mono">/Volumes</span> on
            macOS) or add a custom ingest folder in Settings. You can also launch the Safe Local
            Sandbox to test ingest with a simulated Leica SD card.
          </p>
        </div>
      ) : (
        <>
          <div className="device-bar">
            {devices.map((dev) => (
              <button
                key={dev.id}
                className={`device-card ${selectedDeviceId === dev.id ? 'active' : ''}`}
                onClick={() => setSelectedDeviceId(dev.id)}
              >
                {dev.kind === 'sd_card' || dev.kind === 'sandbox' ? (
                  <Camera size={18} color="var(--accent)" />
                ) : (
                  <HardDrive size={18} color="var(--text-secondary)" />
                )}
                <div>
                  <div style={{ fontWeight: 600, fontSize: 13 }}>{dev.name}</div>
                  <div className="mono" style={{ fontSize: 11, color: 'var(--text-muted)' }}>
                    {dev.hasDcim ? 'DCIM detected' : dev.mountPath}
                  </div>
                </div>
              </button>
            ))}
          </div>

          {lastResult && (
            <div
              className="panel-card"
              style={{
                marginBottom: 18,
                borderColor: 'rgba(79, 184, 135, 0.4)',
                flexDirection: 'row',
                alignItems: 'center',
                justifyContent: 'space-between',
              }}
            >
              <div>
                <div style={{ fontWeight: 600, color: 'var(--status-synced)' }}>
                  Import complete — {lastResult.copiedPhotos} shot(s) copied (
                  {formatBytes(lastResult.bytesCopied)})
                </div>
                <div className="mono" style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
                  {lastResult.albumId}
                </div>
              </div>
              <button
                className="btn btn-primary btn-sm"
                onClick={() => onOpenAlbum(lastResult.albumId)}
              >
                Open Album
              </button>
            </div>
          )}

          {scanning ? (
            <div className="empty-state">
              <h2>Scanning device...</h2>
              <p>Grouping RAW + JPEG pairs and checking against your local &amp; NAS archive.</p>
            </div>
          ) : scan ? (
            <div className="ingest-layout">
              <div>
                {scan.groups.length === 0 ? (
                  <div className="empty-state">
                    <h2>No photos found on this device</h2>
                    <p>Looked inside {scan.device.mountPath}.</p>
                  </div>
                ) : (
                  scan.groups.map((group) => (
                    <section key={group.date} className="date-group">
                      <div className="date-group-header">
                        <div>
                          <span className="mono" style={{ fontSize: 14, fontWeight: 600 }}>
                            {group.date}
                          </span>
                          <span
                            style={{
                              marginLeft: 10,
                              fontSize: 12,
                              color: 'var(--text-secondary)',
                            }}
                          >
                            {group.newCount} new · {group.alreadyImportedCount} already imported ·{' '}
                            <span className="mono">{formatBytes(group.totalBytes)}</span>
                          </span>
                        </div>

                        <div style={{ display: 'flex', gap: 6 }}>
                          {group.newCount > 0 && (
                            <button
                              className="btn btn-sm"
                              onClick={() =>
                                selectGroup(
                                  group.dateCompact,
                                  group.photos.filter((p) => !p.alreadyImported).map((p) => p.id),
                                )
                              }
                            >
                              Select {group.newCount} New
                            </button>
                          )}
                        </div>
                      </div>

                      <div className="photo-grid">
                        {group.photos.map((photo) => {
                          const isSelected = selectedPhotoIds.has(photo.id);
                          const hasRaw = photo.files.some((f) => f.kind === 'raw');
                          const hasJpg = photo.files.some((f) => f.kind === 'jpeg');
                          const thumbUrl = photo.previewPath
                            ? resolveMediaUrl(`/api/ingest/devices/${encodeURIComponent(scan.device.id)}/thumb?file=${encodeURIComponent(photo.previewPath)}`)
                            : undefined;

                          return (
                            <div
                              key={photo.id}
                              className={`ingest-photo-card ${isSelected ? 'selected' : ''} ${
                                photo.alreadyImported ? 'imported' : ''
                              }`}
                              onClick={() => togglePhoto(photo.id)}
                            >
                              <div className="photo-thumb-wrap">
                                {thumbUrl && <img src={thumbUrl} alt={photo.stem} loading="lazy" />}
                                <div className="photo-overlay-top">
                                  <span className="format-pill">
                                    {hasRaw && hasJpg ? 'DNG + JPG' : hasRaw ? 'RAW' : 'JPG'}
                                  </span>
                                </div>
                                <div className="ingest-check">
                                  {isSelected && <Check size={13} strokeWidth={3} />}
                                </div>
                              </div>
                              <div className="photo-tile-foot">
                                <div style={{ minWidth: 0 }}>
                                  <div className="photo-name">{photo.stem}</div>
                                  <div className="photo-sub">
                                    {photo.alreadyImported ? (
                                      <span style={{ color: 'var(--status-synced)' }}>
                                        Imported · {photo.existingAlbumId?.split('/').pop()}
                                      </span>
                                    ) : (
                                      <span className="mono">{formatBytes(photo.totalBytes)}</span>
                                    )}
                                  </div>
                                </div>
                              </div>
                            </div>
                          );
                        })}
                      </div>
                    </section>
                  ))
                )}
              </div>

              <aside className="ingest-panel">
                <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                  <FolderPlus size={16} color="var(--accent)" />
                  <h2 style={{ margin: 0, fontSize: 15 }}>Import Destination</h2>
                </div>

                <div className="field">
                  <label htmlFor="ingest-category">Archive Root</label>
                  <select
                    id="ingest-category"
                    className="select"
                    value={category}
                    onChange={(e) => setCategory(e.target.value as PhotoCategory)}
                  >
                    {PHOTO_CATEGORIES.map((cat) => (
                      <option key={cat} value={cat}>
                        {cat}
                      </option>
                    ))}
                  </select>
                </div>

                <div className="field-row">
                  <div className="field">
                    <label htmlFor="ingest-date">Date Prefix</label>
                    <input
                      id="ingest-date"
                      className="input mono"
                      placeholder="20261224"
                      value={datePrefix}
                      onChange={(e) => setDatePrefix(e.target.value)}
                    />
                  </div>
                  <div className="field">
                    <label>Year Folder</label>
                    <input className="input mono" value={effectiveYear} readOnly />
                  </div>
                </div>

                <div className="field">
                  <label htmlFor="ingest-album-name">Album Title</label>
                  <input
                    id="ingest-album-name"
                    className="input"
                    placeholder="e.g. Tschengla"
                    value={albumName}
                    onChange={(e) => setAlbumName(e.target.value)}
                  />
                </div>

                <div
                  style={{
                    padding: '10px 12px',
                    borderRadius: 6,
                    background: 'var(--bg-canvas)',
                    border: '1px solid var(--border-subtle)',
                  }}
                >
                  <div style={{ fontSize: 11, color: 'var(--text-muted)', marginBottom: 3 }}>
                    Destination on Mac
                  </div>
                  <div className="mono" style={{ fontSize: 12, color: 'var(--accent)', wordBreak: 'break-word' }}>
                    {category}/{effectiveYear}/{effectiveFolderName}
                  </div>
                </div>

                <label
                  style={{
                    display: 'flex',
                    alignItems: 'center',
                    gap: 8,
                    fontSize: 12.5,
                    color: 'var(--text-secondary)',
                    cursor: 'pointer',
                  }}
                >
                  <input
                    type="checkbox"
                    checked={skipAlreadyImported}
                    onChange={(e) => setSkipAlreadyImported(e.target.checked)}
                  />
                  Skip shots already in archive
                </label>

                <button
                  id="btn-run-ingest"
                  className="btn btn-primary"
                  disabled={selectedPhotoIds.size === 0 || ingesting}
                  onClick={handleImport}
                >
                  <Sparkles size={14} />
                  {ingesting
                    ? 'Copying to Mac...'
                    : `Import ${selectedPhotoIds.size} Shot${selectedPhotoIds.size === 1 ? '' : 's'} (${formatBytes(selectedBytes)})`}
                </button>
              </aside>
            </div>
          ) : null}
        </>
      )}
    </div>
  );
}
