import { useEffect, useMemo, useState } from 'react';
import {
  Camera,
  Check,
  ChevronDown,
  ChevronRight,
  Eye,
  FolderOpen,
  FolderPlus,
  HardDrive,
  RefreshCw,
  ShieldCheck,
  Sparkles,
  Unplug,
  X,
} from 'lucide-react';
import {
  AppConfig,
  IngestCandidatePhoto,
  IngestDevice,
  IngestResult,
  IngestScanResult,
} from '@eridani/shared';
import { api, resolveMediaUrl } from '../api/client';
import { formatBytes } from '../utils/format';
import { FolderBrowserModal } from './FolderBrowserModal';

interface IngestViewProps {
  config: AppConfig | null;
  devices: IngestDevice[];
  onRefreshDevices: () => Promise<void>;
  onIngestComplete: (result: IngestResult) => void;
  onOpenAlbum: (albumId: string) => void;
  onNotify: (msg: string, kind?: 'success' | 'error') => void;
}

type FormatFilter = 'all' | 'raw' | 'jpeg' | 'video';

function sanitizeToken(raw: string): string {
  return raw
    .trim()
    .replace(/[\s./\\:]+/g, '-')
    .replace(/[^a-zA-Z0-9_-]/g, '')
    .replace(/^[-_]+|[-_]+$/g, '');
}

function previewRenamedFilename(
  template: string,
  photo: IngestCandidatePhoto,
  seq: number,
  jobCode: string,
): string {
  const tpl = template.trim();
  const primaryFile =
    photo.files.find((f) => f.kind === 'raw') ??
    photo.files.find((f) => f.kind === 'jpeg') ??
    photo.files[0];
  if (!primaryFile) return photo.stem;
  if (!tpl) return primaryFile.name;

  const compact = photo.capturedDateCompact || '';
  const year = /^\d{4}/.test(compact) ? compact.slice(0, 4) : String(new Date().getFullYear());
  const month = /^\d{6}/.test(compact) ? compact.slice(4, 6) : '01';
  const day = /^\d{8}/.test(compact) ? compact.slice(6, 8) : '01';
  const dateHyphen = `${year}-${month}-${day}`;
  const timeMatch = photo.capturedAt?.match(/T(\d{2}):(\d{2}):(\d{2})/);
  const timeHms = timeMatch ? `${timeMatch[1]}${timeMatch[2]}${timeMatch[3]}` : '000000';
  const cam = sanitizeToken(photo.cameraModel ?? '') || 'Camera';
  const lens = sanitizeToken(photo.lensModel ?? '') || 'Lens';
  const orig = sanitizeToken(photo.stem) || photo.stem;
  const job = sanitizeToken(jobCode);

  let stem = tpl
    .replace(/\{year\}/g, year)
    .replace(/\{month\}/g, month)
    .replace(/\{day\}/g, day)
    .replace(/\{date\}/g, dateHyphen)
    .replace(/\{dateCompact\}/g, `${year}${month}${day}`)
    .replace(/\{time\}/g, timeHms)
    .replace(/\{camera\}/g, cam)
    .replace(/\{lens\}/g, lens)
    .replace(/\{orig\}/g, orig)
    .replace(/\{jobCode\}/g, job)
    .replace(/\{seq\}/g, String(seq).padStart(4, '0'));

  stem = stem.replace(/\{seq:(\d+)\}/g, (_, w) =>
    String(seq).padStart(Math.max(1, Math.min(10, Number(w) || 4)), '0'),
  );
  stem = stem.replace(/[\\/:*?"<>|]+/g, '').replace(/\s+/g, '_').replace(/^[_-]+|[_-]+$/g, '');
  if (!stem) return primaryFile.name;

  const dotIdx = primaryFile.name.lastIndexOf('.');
  const ext = dotIdx >= 0 ? primaryFile.name.slice(dotIdx) : '';
  return `${stem}${ext}`;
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
  const metadataPresets = config?.ingestMetadataPresets ?? [];
  const cloudConfigured = useMemo(() => {
    if (!config) return false;
    if (config.cloudMode === 'local') return Boolean(config.cloudLocalPath?.trim());
    if (config.cloudMode === 'ssh')
      return Boolean(config.cloudSshHost?.trim() && config.cloudRemotePath?.trim());
    if (config.cloudMode === 'rclone') return Boolean(config.cloudRcloneRemote?.trim());
    return false;
  }, [config]);

  const [selectedDeviceId, setSelectedDeviceId] = useState<string | null>(null);
  const [scan, setScan] = useState<IngestScanResult | null>(null);
  const [scanning, setScanning] = useState(false);
  const [selectedPhotoIds, setSelectedPhotoIds] = useState<Set<string>>(new Set());
  const [formatFilter, setFormatFilter] = useState<FormatFilter>('all');
  const [previewPhoto, setPreviewPhoto] = useState<IngestCandidatePhoto | null>(null);
  const [focusedPhotoId, setFocusedPhotoId] = useState<string | null>(null);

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
  const [writeManifest, setWriteManifest] = useState<boolean>(true);
  const [advancedOpen, setAdvancedOpen] = useState(false);
  const [filenameTemplate, setFilenameTemplate] = useState<string>(
    () => config?.ingestFilenameTemplate ?? '',
  );
  const [jobCode, setJobCode] = useState('');
  const [backupDir, setBackupDir] = useState('');
  const [browsingBackup, setBrowsingBackup] = useState(false);
  const [autoPushToCloud, setAutoPushToCloud] = useState(false);
  const [metadataPresetId, setMetadataPresetId] = useState('');
  const [stampCreator, setStampCreator] = useState('');
  const [stampCopyright, setStampCopyright] = useState('');
  const [stampKeywords, setStampKeywords] = useState('');
  const [stampCaption, setStampCaption] = useState('');
  const [ejecting, setEjecting] = useState(false);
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
    if (config?.ingestFilenameTemplate !== undefined) {
      setFilenameTemplate(config.ingestFilenameTemplate);
    }
  }, [config?.ingestFilenameTemplate]);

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

  const matchesFormat = (p: IngestCandidatePhoto, filter: FormatFilter): boolean => {
    if (filter === 'all') return true;
    const hasRaw = p.hasRaw ?? p.files.some((f) => f.kind === 'raw');
    const hasJpeg = p.hasJpeg ?? p.files.some((f) => f.kind === 'jpeg' || f.kind === 'image');
    const hasVideo = p.hasVideo ?? p.files.some((f) => f.kind === 'video');
    if (filter === 'raw') return hasRaw;
    if (filter === 'jpeg') return hasJpeg;
    return hasVideo;
  };

  const filteredGroups = useMemo(() => {
    if (!scan) return [];
    return scan.groups
      .map((g) => ({
        ...g,
        photos: g.photos.filter((p) => matchesFormat(p, formatFilter)),
      }))
      .filter((g) => g.photos.length > 0);
  }, [scan, formatFilter]);

  const visiblePhotos = useMemo(
    () => filteredGroups.flatMap((g) => g.photos),
    [filteredGroups],
  );

  // Pre-import keyboard preview (`Space`, `P`, `X`, `Esc`, arrows)
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      if (
        target &&
        (target.tagName === 'INPUT' ||
          target.tagName === 'TEXTAREA' ||
          target.tagName === 'SELECT')
      ) {
        return;
      }
      if (previewPhoto) {
        if (e.key === 'Escape') {
          e.preventDefault();
          setPreviewPhoto(null);
        } else if (e.key === 'p' || e.key === 'P') {
          e.preventDefault();
          setSelectedPhotoIds((prev) => new Set(prev).add(previewPhoto.id));
        } else if (e.key === 'x' || e.key === 'X') {
          e.preventDefault();
          setSelectedPhotoIds((prev) => {
            const next = new Set(prev);
            next.delete(previewPhoto.id);
            return next;
          });
        } else if (e.key === 'ArrowRight' || e.key === 'ArrowLeft') {
          e.preventDefault();
          const idx = visiblePhotos.findIndex((p) => p.id === previewPhoto.id);
          if (idx >= 0) {
            const nextIdx =
              e.key === 'ArrowRight'
                ? Math.min(visiblePhotos.length - 1, idx + 1)
                : Math.max(0, idx - 1);
            setPreviewPhoto(visiblePhotos[nextIdx]);
          }
        }
      } else if (e.key === ' ' && focusedPhotoId) {
        const found = visiblePhotos.find((p) => p.id === focusedPhotoId);
        if (found) {
          e.preventDefault();
          setPreviewPhoto(found);
        }
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [previewPhoto, focusedPhotoId, visiblePhotos]);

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

  const firstSelectedSample = selectedPhotos[0] ?? visiblePhotos[0] ?? null;
  const sampleRenamedPreview = firstSelectedSample
    ? previewRenamedFilename(filenameTemplate, firstSelectedSample, 1, jobCode)
    : null;

  const activeDevice = devices.find((d) => d.id === selectedDeviceId) ?? null;
  const canEjectActive =
    activeDevice && (activeDevice.kind === 'sd_card' || activeDevice.kind === 'camera');

  const togglePhoto = (id: string) => {
    setFocusedPhotoId(id);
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

  const selectVisibleNew = () => {
    const ids = visiblePhotos.filter((p) => !p.alreadyImported).map((p) => p.id);
    setSelectedPhotoIds(new Set(ids));
    const firstNew = filteredGroups.find((g) => g.photos.some((p) => !p.alreadyImported));
    if (firstNew) setDatePrefix(firstNew.dateCompact);
  };

  const handleEject = async () => {
    if (!activeDevice) return;
    setEjecting(true);
    try {
      const res = await api.ejectDevice(activeDevice.id);
      onNotify(res.message, 'success');
      setSelectedDeviceId(null);
      setScan(null);
      await onRefreshDevices();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to eject device', 'error');
    } finally {
      setEjecting(false);
    }
  };

  const ingestBadgeLabel = (photo: IngestCandidatePhoto): string => {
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
    const parsedKeywords = stampKeywords
      .split(',')
      .map((k) => k.trim())
      .filter(Boolean);
    const sharedOpts = {
      skipAlreadyImported,
      rawSubfolder: effectiveRawSubfolder,
      verifyChecksums,
      writeChecksumManifest: writeManifest || verifyChecksums,
      filenameTemplate: filenameTemplate.trim() || undefined,
      jobCode: jobCode.trim() || undefined,
      backupDir: backupDir.trim() || undefined,
      autoPushToCloud: cloudConfigured && autoPushToCloud,
      metadataPresetId: metadataPresetId || undefined,
      creator: stampCreator.trim() || undefined,
      copyright: stampCopyright.trim() || undefined,
      caption: stampCaption.trim() || undefined,
      keywords: parsedKeywords.length > 0 ? parsedKeywords : undefined,
    };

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
          backupCopiedFiles: 0,
          backupVerifiedFiles: 0,
          backupWarnings: [],
          autoPushTriggered: false,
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
            ...sharedOpts,
          });
          agg.albumId = agg.albumId || res.albumId;
          agg.destinationPath = agg.destinationPath || res.destinationPath;
          agg.copiedFiles += res.copiedFiles;
          agg.copiedPhotos += res.copiedPhotos;
          agg.skippedPhotos += res.skippedPhotos;
          agg.bytesCopied += res.bytesCopied;
          agg.verifiedFiles = (agg.verifiedFiles ?? 0) + (res.verifiedFiles ?? 0);
          agg.backupCopiedFiles = (agg.backupCopiedFiles ?? 0) + (res.backupCopiedFiles ?? 0);
          agg.backupVerifiedFiles =
            (agg.backupVerifiedFiles ?? 0) + (res.backupVerifiedFiles ?? 0);
          if (res.backupWarnings?.length) {
            agg.backupWarnings = [...(agg.backupWarnings ?? []), ...res.backupWarnings];
          }
          if (res.autoPushTriggered) agg.autoPushTriggered = true;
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
          ...sharedOpts,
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
        <div style={{ display: 'flex', gap: 8 }}>
          {canEjectActive && (
            <button
              type="button"
              className="btn btn-sm"
              disabled={ejecting || ingesting}
              onClick={handleEject}
            >
              <Unplug size={14} />
              {ejecting ? 'Ejecting...' : 'Eject Card'}
            </button>
          )}
          <button id="btn-refresh-devices" className="btn btn-sm" onClick={() => onRefreshDevices()}>
            <RefreshCw size={14} />
            Rescan Devices
          </button>
        </div>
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
                  {lastResult.verifiedFiles ? ` · ${lastResult.verifiedFiles} SHA-256 verified` : ''}
                  {lastResult.backupCopiedFiles
                    ? ` · ${lastResult.backupCopiedFiles} backed up`
                    : ''}
                  {lastResult.autoPushTriggered ? ' · auto-push queued' : ''})
                </div>
                <div className="mono" style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
                  {(lastResult.albumIds?.length ?? 0) > 1
                    ? lastResult.albumIds?.join(' · ')
                    : lastResult.albumId}
                </div>
                {(lastResult.backupWarnings?.length ?? 0) > 0 && (
                  <div style={{ fontSize: 12, color: 'var(--status-pending)', marginTop: 4 }}>
                    Backup warning: {lastResult.backupWarnings?.[0]}
                  </div>
                )}
              </div>
              <div style={{ display: 'flex', gap: 8 }}>
                {canEjectActive && (
                  <button
                    type="button"
                    className="btn btn-sm"
                    disabled={ejecting}
                    onClick={handleEject}
                  >
                    <Unplug size={13} />
                    Eject Card
                  </button>
                )}
                <button
                  className="btn btn-primary btn-sm"
                  onClick={() => onOpenAlbum(lastResult.albumId)}
                >
                  Open Album
                </button>
              </div>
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
                <div className="ingest-toolbar">
                  <div className="ingest-filter-pills" role="group" aria-label="Filter by format">
                    {(['all', 'raw', 'jpeg', 'video'] as FormatFilter[]).map((fmt) => (
                      <button
                        key={fmt}
                        type="button"
                        className={`filter-pill ${formatFilter === fmt ? 'active' : ''}`}
                        onClick={() => setFormatFilter(fmt)}
                      >
                        {fmt === 'all' ? 'All' : fmt.toUpperCase()}
                      </button>
                    ))}
                  </div>
                  {visiblePhotos.some((p) => !p.alreadyImported) && (
                    <button
                      type="button"
                      className="btn btn-sm"
                      onClick={selectVisibleNew}
                    >
                      Select Visible New ({visiblePhotos.filter((p) => !p.alreadyImported).length})
                    </button>
                  )}
                </div>

                {filteredGroups.length === 0 ? (
                  <div className="empty-state">
                    <h2>No matching media found</h2>
                    <p>
                      {formatFilter === 'all'
                        ? `Looked inside ${scan.device.mountPath}.`
                        : `No ${formatFilter.toUpperCase()} files match the current filter.`}
                    </p>
                  </div>
                ) : (
                  filteredGroups.map((group) => {
                    const groupNewCount = group.photos.filter((p) => !p.alreadyImported).length;
                    return (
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
                              {groupNewCount} new · {group.photos.length - groupNewCount} already
                              imported · <span className="mono">{formatBytes(group.totalBytes)}</span>
                            </span>
                          </div>

                          <div style={{ display: 'flex', gap: 6 }}>
                            {groupNewCount > 0 && (
                              <button
                                className="btn btn-sm"
                                onClick={() =>
                                  selectGroup(
                                    group.dateCompact,
                                    group.photos
                                      .filter((p) => !p.alreadyImported)
                                      .map((p) => p.id),
                                  )
                                }
                              >
                                Select {groupNewCount} New
                              </button>
                            )}
                          </div>
                        </div>

                        <div className="photo-grid">
                          {group.photos.map((photo) => {
                            const isSelected = selectedPhotoIds.has(photo.id);
                            const thumbUrl = photo.previewPath
                              ? resolveMediaUrl(
                                  `/api/ingest/devices/${encodeURIComponent(scan.device.id)}/thumb?file=${encodeURIComponent(photo.previewPath)}`,
                                )
                              : undefined;

                            return (
                              <div
                                key={photo.id}
                                className={`ingest-photo-card ${isSelected ? 'selected' : ''} ${
                                  photo.alreadyImported ? 'imported' : ''
                                }`}
                                onClick={() => togglePhoto(photo.id)}
                                onMouseEnter={() => setFocusedPhotoId(photo.id)}
                              >
                                <div className="photo-thumb-wrap">
                                  {thumbUrl && (
                                    <img src={thumbUrl} alt={photo.stem} loading="lazy" />
                                  )}
                                  <div className="photo-overlay-top">
                                    <span className="format-pill">{ingestBadgeLabel(photo)}</span>
                                    <button
                                      type="button"
                                      className="ingest-preview-btn"
                                      title="Quick preview (Space)"
                                      onClick={(e) => {
                                        e.stopPropagation();
                                        setFocusedPhotoId(photo.id);
                                        setPreviewPhoto(photo);
                                      }}
                                    >
                                      <Eye size={12} />
                                    </button>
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
                                        <span className="mono">
                                          {formatBytes(photo.totalBytes)}
                                        </span>
                                      )}
                                    </div>
                                  </div>
                                </div>
                              </div>
                            );
                          })}
                        </div>
                      </section>
                    );
                  })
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
                        {r.label}
                        {r.path ? ` (${r.path}/)` : ' (Single root)'}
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

                <div className="ingest-advanced-box">
                  <button
                    type="button"
                    className="ingest-advanced-toggle"
                    onClick={() => setAdvancedOpen((v) => !v)}
                  >
                    {advancedOpen ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
                    <ShieldCheck size={14} color="var(--accent)" />
                    <span>Rename, 2nd Backup &amp; Metadata</span>
                  </button>

                  {advancedOpen && (
                    <div className="ingest-advanced-body">
                      <div className="field">
                        <label htmlFor="ingest-filename-tpl">Filename Template (optional)</label>
                        <input
                          id="ingest-filename-tpl"
                          className="input mono"
                          placeholder="Keep original filename"
                          value={filenameTemplate}
                          onChange={(e) => setFilenameTemplate(e.target.value)}
                        />
                        <div className="ingest-chip-row">
                          <button
                            type="button"
                            className="chip-btn"
                            onClick={() => setFilenameTemplate('')}
                          >
                            Keep Original
                          </button>
                          <button
                            type="button"
                            className="chip-btn mono"
                            onClick={() => setFilenameTemplate('{dateCompact}_{seq}_{orig}')}
                          >
                            {'{dateCompact}_{seq}_{orig}'}
                          </button>
                          <button
                            type="button"
                            className="chip-btn mono"
                            onClick={() => setFilenameTemplate('{dateCompact}_{camera}_{seq}')}
                          >
                            {'{dateCompact}_{camera}_{seq}'}
                          </button>
                        </div>
                        {sampleRenamedPreview && (
                          <div
                            className="mono"
                            style={{ fontSize: 11, color: 'var(--text-muted)', marginTop: 4 }}
                          >
                            Preview: {sampleRenamedPreview}
                          </div>
                        )}
                      </div>

                      <div className="field">
                        <label htmlFor="ingest-job-code">Job Code (optional)</label>
                        <input
                          id="ingest-job-code"
                          className="input mono"
                          placeholder="e.g. client-shoot"
                          value={jobCode}
                          onChange={(e) => setJobCode(e.target.value)}
                        />
                      </div>

                      <div className="field">
                        <label htmlFor="ingest-backup-dir">2nd Backup Folder (single-read)</label>
                        <div style={{ display: 'flex', gap: 6 }}>
                          <input
                            id="ingest-backup-dir"
                            className="input mono"
                            placeholder="Optional external backup path"
                            value={backupDir}
                            onChange={(e) => setBackupDir(e.target.value)}
                            style={{ flex: 1, minWidth: 0 }}
                          />
                          <button
                            type="button"
                            className="btn btn-sm"
                            onClick={() => setBrowsingBackup(true)}
                            title="Browse backup folder"
                          >
                            <FolderOpen size={13} />
                          </button>
                        </div>
                      </div>

                      <div className="field">
                        <label htmlFor="ingest-meta-preset">Metadata Preset</label>
                        <select
                          id="ingest-meta-preset"
                          className="select"
                          value={metadataPresetId}
                          onChange={(e) => {
                            const id = e.target.value;
                            setMetadataPresetId(id);
                            const preset = metadataPresets.find((p) => p.id === id);
                            if (preset) {
                              setStampCreator(preset.creator ?? '');
                              setStampCopyright(preset.copyright ?? '');
                              setStampKeywords((preset.keywords ?? []).join(', '));
                            }
                          }}
                        >
                          <option value="">None</option>
                          {metadataPresets.map((p) => (
                            <option key={p.id} value={p.id}>
                              {p.name}
                            </option>
                          ))}
                        </select>
                      </div>

                      <div className="field-row">
                        <div className="field">
                          <label htmlFor="ingest-creator">Creator</label>
                          <input
                            id="ingest-creator"
                            className="input"
                            placeholder="Photographer name"
                            value={stampCreator}
                            onChange={(e) => setStampCreator(e.target.value)}
                          />
                        </div>
                        <div className="field">
                          <label htmlFor="ingest-copyright">Copyright</label>
                          <input
                            id="ingest-copyright"
                            className="input"
                            placeholder="(c) {year} Name"
                            value={stampCopyright}
                            onChange={(e) => setStampCopyright(e.target.value)}
                          />
                        </div>
                      </div>

                      <div className="field">
                        <label htmlFor="ingest-keywords">Keywords (comma-separated)</label>
                        <input
                          id="ingest-keywords"
                          className="input"
                          placeholder="Travel, Mountains"
                          value={stampKeywords}
                          onChange={(e) => setStampKeywords(e.target.value)}
                        />
                      </div>

                      <div className="field">
                        <label htmlFor="ingest-caption">Shoot Caption (optional)</label>
                        <input
                          id="ingest-caption"
                          className="input"
                          placeholder="Applied to .xmp sidecars"
                          value={stampCaption}
                          onChange={(e) => setStampCaption(e.target.value)}
                        />
                      </div>
                    </div>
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
                    Local Destination
                    {splitByDate && !customRelativePath.trim() && selectedDateGroups.length > 1
                      ? `s (${selectedDateGroups.length})`
                      : ''}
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
                    <div
                      className="mono"
                      style={{ fontSize: 12, color: 'var(--accent)', wordBreak: 'break-word' }}
                    >
                      {fullDestPreview}
                    </div>
                  )}
                  {effectiveRawSubfolder && (
                    <div
                      className="mono"
                      style={{ fontSize: 11, color: 'var(--text-muted)', marginTop: 4 }}
                    >
                      RAWs → &lt;album&gt;/{effectiveRawSubfolder}/
                    </div>
                  )}
                </div>

                {selectedDateGroups.length > 1 && !customRelativePath.trim() && (
                  <label className="checkbox-row">
                    <input
                      type="checkbox"
                      checked={splitByDate}
                      onChange={(e) => setSplitByDate(e.target.checked)}
                    />
                    Split into separate folders per date ({selectedDateGroups.length} albums)
                  </label>
                )}

                <label className="checkbox-row">
                  <input
                    type="checkbox"
                    checked={verifyChecksums}
                    onChange={(e) => setVerifyChecksums(e.target.checked)}
                  />
                  Verify SHA-256 checksums after copy
                </label>

                <label className="checkbox-row">
                  <input
                    type="checkbox"
                    checked={writeManifest || verifyChecksums}
                    disabled={verifyChecksums}
                    onChange={(e) => setWriteManifest(e.target.checked)}
                  />
                  Write SHA-256 checksum manifest
                </label>

                <label
                  className="checkbox-row"
                  title={
                    cloudConfigured
                      ? 'Queue a background sync push to your cold archive after ingest'
                      : 'Configure cloud storage in Settings first'
                  }
                >
                  <input
                    type="checkbox"
                    checked={cloudConfigured && autoPushToCloud}
                    disabled={!cloudConfigured}
                    onChange={(e) => setAutoPushToCloud(e.target.checked)}
                  />
                  Auto-push to Cold Archive after ingest
                </label>

                <label className="checkbox-row">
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

      {previewPhoto && scan && (
        <div
          className="modal-backdrop"
          onClick={() => setPreviewPhoto(null)}
          role="dialog"
          aria-modal="true"
          aria-label="Pre-import quick preview"
        >
          <div className="ingest-preview-modal" onClick={(e) => e.stopPropagation()}>
            <div className="ingest-preview-header">
              <div>
                <strong className="mono">{previewPhoto.stem}</strong>
                <span style={{ marginLeft: 10, fontSize: 12, color: 'var(--text-muted)' }}>
                  {previewPhoto.cameraModel ? `${previewPhoto.cameraModel} · ` : ''}
                  {formatBytes(previewPhoto.totalBytes)}
                </span>
              </div>
              <div style={{ display: 'flex', gap: 8, alignItems: 'center' }}>
                <button
                  type="button"
                  className={`btn btn-sm ${selectedPhotoIds.has(previewPhoto.id) ? 'btn-primary' : ''}`}
                  onClick={() => togglePhoto(previewPhoto.id)}
                >
                  <Check size={13} />
                  {selectedPhotoIds.has(previewPhoto.id) ? 'Included (X to exclude)' : 'Excluded (P to include)'}
                </button>
                <button
                  type="button"
                  className="btn btn-sm"
                  onClick={() => setPreviewPhoto(null)}
                >
                  <X size={14} />
                </button>
              </div>
            </div>
            <div className="ingest-preview-stage">
              {previewPhoto.previewPath && (
                <img
                  src={resolveMediaUrl(
                    `/api/ingest/devices/${encodeURIComponent(scan.device.id)}/thumb?file=${encodeURIComponent(previewPhoto.previewPath)}`,
                  )}
                  alt={previewPhoto.stem}
                />
              )}
            </div>
          </div>
        </div>
      )}

      {browsingBackup && (
        <FolderBrowserModal
          title="Select 2nd Backup Folder"
          initialPath={backupDir || config?.localRoot || ''}
          onSelect={(path) => {
            setBackupDir(path);
            setBrowsingBackup(false);
          }}
          onClose={() => setBrowsingBackup(false)}
        />
      )}
    </div>
  );
}
