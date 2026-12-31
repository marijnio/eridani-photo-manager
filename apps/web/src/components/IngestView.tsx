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
  AppConfig,
  IngestDevice,
  IngestResult,
  IngestScanResult,
} from '@eridani/shared';
import { api, resolveMediaUrl } from '../api/client';
import { formatBytes } from '../utils/format';

interface IngestViewProps {
  config: AppConfig | null;
  devices: IngestDevice[];
  onRefreshDevices: () => Promise<void>;
  onIngestComplete: (result: IngestResult) => void;
  onOpenAlbum: (albumId: string) => void;
  onNotify: (msg: string, kind?: 'success' | 'error') => void;
}

export function IngestView({
  config,
  devices,
  onRefreshDevices,
  onIngestComplete,
  onOpenAlbum,
  onNotify,
}: IngestViewProps) {
  const roots = config?.roots ?? [];
  const [selectedDeviceId, setSelectedDeviceId] = useState<string | null>(null);
  const [scan, setScan] = useState<IngestScanResult | null>(null);
  const [scanning, setScanning] = useState(false);
  const [selectedPhotoIds, setSelectedPhotoIds] = useState<Set<string>>(new Set());

  const [rootId, setRootId] = useState<string>(() => roots[0]?.id ?? '');
  const [albumName, setAlbumName] = useState('');
  const [datePrefix, setDatePrefix] = useState('');
  const [customRelativePath, setCustomRelativePath] = useState('');
  const [rawSubfolderEnabled, setRawSubfolderEnabled] = useState<boolean>(() =>
    Boolean(config?.ingestRawSubfolder?.trim()),
  );
  const [rawSubfolderName, setRawSubfolderName] = useState<string>(
    () => config?.ingestRawSubfolder?.trim() || 'Raw',
  );
  const [skipAlreadyImported, setSkipAlreadyImported] = useState(true);
  const [splitByDate, setSplitByDate] = useState(true);
  const [verifyChecksums, setVerifyChecksums] = useState<boolean>(() => {
    try {
      const v = window.localStorage.getItem('eridani.ingest.verifyChecksums');
      return v === null ? true : v === '1';
    } catch {
      return true;
    }
  });
  const [ingesting, setIngesting] = useState(false);
  const [lastResult, setLastResult] = useState<
    (IngestResult & { albumIds?: string[] }) | null
  >(null);

  useEffect(() => {
    try {
      window.localStorage.setItem('eridani.ingest.verifyChecksums', verifyChecksums ? '1' : '0');
    } catch {
      // ignore storage errors
    }
  }, [verifyChecksums]);

  useEffect(() => {
    const cfgRaw = config?.ingestRawSubfolder?.trim() ?? '';
    setRawSubfolderEnabled(Boolean(cfgRaw));
    if (cfgRaw) setRawSubfolderName(cfgRaw);
  }, [config?.ingestRawSubfolder]);

  useEffect(() => {
    if (roots.length > 0 && !roots.some((r) => r.id === rootId)) {
      setRootId(roots[0].id);
    }
  }, [roots, rootId]);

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

  const formatTemplateForDate = (rawCompact: string): string => {
    const cleanCompact = rawCompact.trim().replace(/-/g, '');
    const year = /^\d{4}/.test(cleanCompact)
      ? cleanCompact.slice(0, 4)
      : String(new Date().getFullYear());
    const dateHyphen = /^\d{8}$/.test(cleanCompact)
      ? `${cleanCompact.slice(0, 4)}-${cleanCompact.slice(4, 6)}-${cleanCompact.slice(6, 8)}`
      : rawCompact.trim();
    const monthMatch = dateHyphen.match(/^\d{4}-(\d{2})-/);
    const dayMatch = dateHyphen.match(/^\d{4}-\d{2}-(\d{2})$/);
    const month = monthMatch ? monthMatch[1] : String(new Date().getMonth() + 1).padStart(2, '0');
    const day = dayMatch ? dayMatch[1] : String(new Date().getDate()).padStart(2, '0');
    const tpl = config?.ingestFolderTemplate?.trim() || '{year}/{dateCompact} {title}';
    const cleanTitle = albumName.trim() || 'New Shoot';
    return tpl
      .replace(/\{year\}/g, year)
      .replace(/\{month\}/g, month)
      .replace(/\{day\}/g, day)
      .replace(/\{dateCompact\}/g, cleanCompact)
      .replace(/\{date\}/g, dateHyphen)
      .replace(/\{title\}/g, cleanTitle)
      .replace(/\/+/g, '/')
      .replace(/\s+\//g, '/')
      .replace(/\/\s+/g, '/')
      .replace(/^\/+|\/+$/g, '')
      .trim();
  };

  const selectedDateGroups = useMemo(() => {
    const map = new Map<string, { date: string; dateCompact: string; photoIds: string[] }>();
    for (const p of selectedPhotos) {
      const key = p.capturedDateCompact;
      const existing = map.get(key);
      if (existing) {
        existing.photoIds.push(p.id);
      } else {
        map.set(key, {
          date: p.capturedDate,
          dateCompact: p.capturedDateCompact,
          photoIds: [p.id],
        });
      }
    }
    return Array.from(map.values()).sort((a, b) => a.dateCompact.localeCompare(b.dateCompact));
  }, [selectedPhotos]);

  const effectiveYear = useMemo(() => {
    const m = datePrefix.match(/^(\d{4})/);
    if (m) return m[1];
    return String(new Date().getFullYear());
  }, [datePrefix]);

  const relativeAlbumPath = useMemo(() => {
    if (customRelativePath.trim()) {
      return customRelativePath.trim().replace(/^\/+|\/+$/g, '');
    }
    return formatTemplateForDate(datePrefix);
  }, [customRelativePath, config?.ingestFolderTemplate, albumName, datePrefix]);

  const selectedRoot = roots.find((r) => r.id === rootId) ?? roots[0];
  const fullDestPreview = selectedRoot?.path
    ? `${selectedRoot.path}/${relativeAlbumPath}`
    : relativeAlbumPath;
  const effectiveRawSubfolder = rawSubfolderEnabled ? rawSubfolderName.trim() : '';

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

  const selectAllNew = () => {
    if (!scan) return;
    const ids = allPhotos.filter((p) => !p.alreadyImported).map((p) => p.id);
    setSelectedPhotoIds(new Set(ids));
    const firstNewGroup = scan.groups.find((g) => g.newCount > 0);
    if (firstNewGroup) setDatePrefix(firstNewGroup.dateCompact);
  };

  const ingestBadgeLabel = (photo: (typeof allPhotos)[number]): string => {
    const raw = photo.files.find((f) => f.kind === 'raw');
    const hasJpg = photo.files.some((f) => f.kind === 'jpeg');
    const vid = photo.files.find((f) => f.kind === 'video');
    const parts: string[] = [];
    if (raw) parts.push(raw.name.split('.').pop()?.toUpperCase() || 'RAW');
    if (hasJpg) parts.push('JPG');
    if (vid) parts.push(vid.name.split('.').pop()?.toUpperCase() || 'VIDEO');
    return parts.join(' + ') || 'IMG';
  };

  const handleImport = async () => {
    if (!selectedDeviceId || selectedPhotoIds.size === 0 || !selectedRoot) return;
    setIngesting(true);
    try {
      const willSplit = splitByDate && !customRelativePath.trim() && selectedDateGroups.length > 1;
      if (willSplit) {
        const agg: IngestResult & { albumIds: string[] } = {
          albumId: '',
          destinationPath: '',
          copiedFiles: 0,
          copiedPhotos: 0,
          skippedPhotos: 0,
          bytesCopied: 0,
          verifiedFiles: 0,
          errors: [],
          albumIds: [],
        };
        for (const grp of selectedDateGroups) {
          const destRel = formatTemplateForDate(grp.dateCompact);
          const res = await api.runIngest({
            deviceId: selectedDeviceId,
            photoIds: grp.photoIds,
            rootId: selectedRoot.id,
            relativeAlbumPath: destRel,
            skipAlreadyImported,
            rawSubfolder: effectiveRawSubfolder,
            verifyChecksums,
          });
          agg.albumId = agg.albumId || res.albumId;
          agg.destinationPath = agg.destinationPath || res.destinationPath;
          agg.copiedFiles += res.copiedFiles;
          agg.copiedPhotos += res.copiedPhotos;
          agg.skippedPhotos += res.skippedPhotos;
          agg.bytesCopied += res.bytesCopied;
          agg.verifiedFiles = (agg.verifiedFiles ?? 0) + (res.verifiedFiles ?? 0);
          agg.errors.push(...res.errors);
          if (!agg.albumIds.includes(res.albumId)) agg.albumIds.push(res.albumId);
        }
        setLastResult(agg);
        onIngestComplete(agg);
        onNotify(
          `Imported ${agg.copiedPhotos} photo(s) into ${agg.albumIds.length} album(s)${verifyChecksums ? ` (${agg.verifiedFiles} verified)` : ''}.`,
          agg.errors.length > 0 ? 'error' : 'success',
        );
      } else {
        const result = await api.runIngest({
          deviceId: selectedDeviceId,
          photoIds: Array.from(selectedPhotoIds),
          rootId: selectedRoot.id,
          relativeAlbumPath,
          skipAlreadyImported,
          rawSubfolder: effectiveRawSubfolder,
          verifyChecksums,
        });
        setLastResult({ ...result, albumIds: [result.albumId] });
        onIngestComplete(result);
        onNotify(
          `Imported ${result.copiedPhotos} photo(s) (${result.copiedFiles} files${verifyChecksums ? `, ${result.verifiedFiles ?? 0} verified` : ''}) to ${result.albumId}`,
          result.errors.length > 0 ? 'error' : 'success',
        );
      }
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
            Insert an SD card or removable drive, or add a custom ingest folder in Settings. You can
            also launch the Safe Local Sandbox to test ingest with a simulated SD card.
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
                gap: 12,
                flexWrap: 'wrap',
              }}
            >
              <div>
                <div style={{ fontWeight: 600, color: 'var(--status-synced)' }}>
                  Import complete — {lastResult.copiedPhotos} shot(s) copied (
                  {formatBytes(lastResult.bytesCopied)}
                  {lastResult.verifiedFiles ? ` · ${lastResult.verifiedFiles} SHA-256 verified` : ''})
                </div>
                <div className="mono" style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
                  {(lastResult.albumIds?.length ?? 0) > 1
                    ? lastResult.albumIds?.join(' · ')
                    : lastResult.albumId}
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
              <p>Grouping RAW + JPEG pairs and checking against your local &amp; cloud archive.</p>
            </div>
          ) : scan ? (
            <div className="ingest-layout">
              <div>
                {scan.newPhotos > 0 && scan.groups.length > 1 && (
                  <div
                    style={{
                      display: 'flex',
                      justifyContent: 'flex-end',
                      marginBottom: 10,
                    }}
                  >
                    <button
                      type="button"
                      className="btn btn-sm"
                      onClick={selectAllNew}
                    >
                      Select All New Across Dates ({scan.newPhotos})
                    </button>
                  </div>
                )}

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
                                    {ingestBadgeLabel(photo)}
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
                  <label htmlFor="ingest-root">Archive Root</label>
                  <select
                    id="ingest-root"
                    className="select"
                    value={rootId}
                    onChange={(e) => setRootId(e.target.value)}
                  >
                    {roots.map((r) => (
                      <option key={r.id} value={r.id}>
                        {r.label}{r.path ? ` (${r.path}/)` : ' (Single root)'}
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
                    placeholder="e.g. Mountain Ridge"
                    value={albumName}
                    onChange={(e) => setAlbumName(e.target.value)}
                  />
                </div>

                <div className="field">
                  <label htmlFor="ingest-custom-path">Override Relative Path (optional)</label>
                  <input
                    id="ingest-custom-path"
                    className="input mono"
                    placeholder={config?.ingestFolderTemplate || '{year}/{dateCompact} {title}'}
                    value={customRelativePath}
                    onChange={(e) => setCustomRelativePath(e.target.value)}
                  />
                </div>

                <div
                  style={{
                    display: 'flex',
                    flexDirection: 'column',
                    gap: 6,
                    padding: '10px 12px',
                    borderRadius: 6,
                    background: 'var(--bg-canvas)',
                    border: '1px solid var(--border-subtle)',
                  }}
                >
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
                      id="ingest-raw-subfolder-toggle"
                      type="checkbox"
                      checked={rawSubfolderEnabled}
                      onChange={(e) => setRawSubfolderEnabled(e.target.checked)}
                    />
                    Place RAW files in a subfolder
                  </label>
                  {rawSubfolderEnabled && (
                    <input
                      id="ingest-raw-subfolder-name"
                      className="input mono"
                      placeholder="Raw"
                      value={rawSubfolderName}
                      onChange={(e) => setRawSubfolderName(e.target.value)}
                    />
                  )}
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
                    Local Destination{splitByDate && !customRelativePath.trim() && selectedDateGroups.length > 1 ? `s (${selectedDateGroups.length})` : ''}
                  </div>
                  {splitByDate && !customRelativePath.trim() && selectedDateGroups.length > 1 ? (
                    <div style={{ display: 'flex', flexDirection: 'column', gap: 3 }}>
                      {selectedDateGroups.map((g) => {
                        const rel = formatTemplateForDate(g.dateCompact);
                        const full = selectedRoot?.path ? `${selectedRoot.path}/${rel}` : rel;
                        return (
                          <div
                            key={g.dateCompact}
                            className="mono"
                            style={{ fontSize: 11.5, color: 'var(--accent)', wordBreak: 'break-word' }}
                          >
                            {full} ({g.photoIds.length})
                          </div>
                        );
                      })}
                    </div>
                  ) : (
                    <div className="mono" style={{ fontSize: 12, color: 'var(--accent)', wordBreak: 'break-word' }}>
                      {fullDestPreview}
                    </div>
                  )}
                  {effectiveRawSubfolder && (
                    <div className="mono" style={{ fontSize: 11, color: 'var(--text-muted)', marginTop: 4 }}>
                      RAWs → &lt;album&gt;/{effectiveRawSubfolder}/
                    </div>
                  )}
                </div>

                {selectedDateGroups.length > 1 && !customRelativePath.trim() && (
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
                      checked={splitByDate}
                      onChange={(e) => setSplitByDate(e.target.checked)}
                    />
                    Split into separate folders per date ({selectedDateGroups.length} albums)
                  </label>
                )}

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
                    checked={verifyChecksums}
                    onChange={(e) => setVerifyChecksums(e.target.checked)}
                  />
                  Verify SHA-256 checksums after copy
                </label>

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
                    ? 'Copying to local...'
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
