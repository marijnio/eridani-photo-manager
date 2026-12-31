import { Suspense, lazy, useCallback, useEffect, useRef, useState } from 'react';
import { BookOpen, RefreshCw } from 'lucide-react';
import {
  AlbumDetail,
  AlbumSummary,
  AppConfig,
  ArchivesOverview,
  BatchMetadataPatch,
  CollectionSummary,
  DeletePhotosResult,
  ExportPhotoItem,
  IngestDevice,
  LiveJobState,
  OpenArchiveRequest,
  PhotoRatingPatch,
  PhotoUnit,
  PublishOverview,
  SandboxStatus,
  ServerEvent,
} from '@eridani/shared';
import { api, resolveMediaUrl } from './api/client';
import { docsUrl } from './utils/docs';
import { formatBytes } from './utils/format';
import { ActiveTab, Sidebar } from './components/Sidebar';
import { ArchiveLauncher } from './components/ArchiveLauncher';
import { AlbumGrid } from './components/AlbumGrid';
import { PhotoGrid } from './components/PhotoGrid';
import { LiveJobBar } from './components/LiveJobBar';

const CollectionsView = lazy(() =>
  import('./components/CollectionsView').then((m) => ({ default: m.CollectionsView })),
);
const SearchView = lazy(() =>
  import('./components/SearchView').then((m) => ({ default: m.SearchView })),
);
const StorageView = lazy(() =>
  import('./components/StorageView').then((m) => ({ default: m.StorageView })),
);
const IngestView = lazy(() =>
  import('./components/IngestView').then((m) => ({ default: m.IngestView })),
);
const SyncView = lazy(() =>
  import('./components/SyncView').then((m) => ({ default: m.SyncView })),
);
const PublishView = lazy(() =>
  import('./components/PublishView').then((m) => ({ default: m.PublishView })),
);
const SettingsView = lazy(() =>
  import('./components/SettingsView').then((m) => ({ default: m.SettingsView })),
);
const SyncCompareModal = lazy(() =>
  import('./components/SyncCompareModal').then((m) => ({ default: m.SyncCompareModal })),
);

interface ToastState {
  message: string;
  kind: 'success' | 'error';
}

export function App() {
  const scrollBodyRef = useRef<HTMLDivElement>(null);
  const activeAlbumIdRef = useRef<string | null>(null);
  const sseRefreshTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  const [activeTab, setActiveTab] = useState<ActiveTab>('albums');
  const [config, setConfig] = useState<AppConfig | null>(null);
  const [sandbox, setSandbox] = useState<SandboxStatus | null>(null);
  const [archivesOverview, setArchivesOverview] = useState<ArchivesOverview | null>(null);
  const [showArchiveLauncher, setShowArchiveLauncher] = useState(false);
  const [albums, setAlbums] = useState<AlbumSummary[]>([]);
  const [collections, setCollections] = useState<CollectionSummary[]>([]);
  const [cloudReachable, setCloudReachable] = useState(false);
  const [cloudError, setCloudError] = useState<string | undefined>();
  const [devices, setDevices] = useState<IngestDevice[]>([]);
  const [publishOverview, setPublishOverview] = useState<PublishOverview | null>(null);
  const [selectedPublishProfileId, setSelectedPublishProfileId] = useState<string | undefined>();
  const publishProfileIdRef = useRef<string | undefined>(undefined);

  useEffect(() => {
    publishProfileIdRef.current = selectedPublishProfileId;
  }, [selectedPublishProfileId]);

  const [selectedRootId, setSelectedRootId] = useState<string | 'all'>('all');
  const [selectedYear, setSelectedYear] = useState<string | 'all'>('all');
  const [activeAlbum, setActiveAlbum] = useState<AlbumDetail | null>(null);
  const [initialPhotoId, setInitialPhotoId] = useState<string | undefined>();
  const [compareTarget, setCompareTarget] = useState<{ albumId: string; title?: string } | null>(null);
  const [liveJobs, setLiveJobs] = useState<LiveJobState[]>([]);

  const [loading, setLoading] = useState(true);
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [launchingSandbox, setLaunchingSandbox] = useState(false);
  const [toast, setToast] = useState<ToastState | null>(null);

  useEffect(() => {
    activeAlbumIdRef.current = activeAlbum?.id ?? null;
  }, [activeAlbum?.id]);

  useEffect(() => {
    if (scrollBodyRef.current) {
      scrollBodyRef.current.scrollTop = 0;
    }
  }, [activeTab, activeAlbum?.id]);

  const notify = useCallback((message: string, kind: 'success' | 'error' = 'success') => {
    setToast({ message, kind });
  }, []);

  useEffect(() => {
    if (!toast) return;
    const t = setTimeout(() => setToast(null), 4200);
    return () => clearTimeout(t);
  }, [toast]);

  const refreshAll = useCallback(
    async (forceRefresh = false, profileOverride?: string) => {
      try {
        const effProfile = profileOverride ?? publishProfileIdRef.current;
        const [cfgRes, albRes, devRes, pubRes, colRes] = await Promise.all([
          api.getConfig(),
          api.listAlbums(forceRefresh),
          api.listDevices(),
          api.getPublishStatus(effProfile).catch(() => null),
          api.listCollections().catch(() => null),
        ]);
        setConfig(cfgRes.config);
        setSandbox(cfgRes.sandbox);
        if (cfgRes.archives) {
          setArchivesOverview(cfgRes.archives);
        }
        setAlbums(albRes.albums);
        setCloudReachable(albRes.cloudReachable);
        setCloudError(albRes.cloudError);
        setDevices(devRes.devices);
        if (pubRes) {
          setPublishOverview(pubRes);
          setSelectedPublishProfileId(pubRes.activeProfileId);
        }
        if (colRes) {
          setCollections(colRes.collections);
        }
      } catch (err) {
        notify(err instanceof Error ? err.message : 'Failed to load workspace', 'error');
      } finally {
        setLoading(false);
      }
    },
    [notify],
  );

  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const overview = await api.listArchives();
        if (cancelled) return;
        setArchivesOverview(overview);
        setSandbox(overview.sandbox);
        if (overview.shouldPromptOnStartup) {
          setShowArchiveLauncher(true);
          setLoading(false);
          return;
        }
      } catch {
        // Fallback cleanly to standard startup load if archive listing fails.
      }
      if (!cancelled) {
        await refreshAll(false);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [refreshAll]);

  // Global Cmd/Ctrl+K shortcut opens Search tab
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        setActiveTab('search');
        setActiveAlbum(null);
        setTimeout(() => {
          document.getElementById('global-search-input')?.focus();
        }, 60);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  // Live SSE stream from Rust backend (notify watcher, SD cards, job progress)
  useEffect(() => {
    const eventsUrl = resolveMediaUrl('/api/events') ?? '/api/events';
    let source: EventSource | null = null;

    const scheduleRefresh = (albumId?: string) => {
      if (sseRefreshTimerRef.current) {
        clearTimeout(sseRefreshTimerRef.current);
      }
      sseRefreshTimerRef.current = setTimeout(async () => {
        try {
          const [albRes, pubRes, colRes] = await Promise.all([
            api.listAlbums(false),
            api.getPublishStatus(publishProfileIdRef.current).catch(() => null),
            api.listCollections().catch(() => null),
          ]);
          setAlbums(albRes.albums);
          setCloudReachable(albRes.cloudReachable);
          setCloudError(albRes.cloudError);
          if (pubRes) setPublishOverview(pubRes);
          if (colRes) setCollections(colRes.collections);
          const currentOpen = activeAlbumIdRef.current;
          if (currentOpen && (!albumId || albumId === currentOpen)) {
            const detail = await api.getAlbum(currentOpen).catch(() => null);
            if (detail && activeAlbumIdRef.current === currentOpen) {
              setActiveAlbum(detail);
            }
          }
        } catch {
          // Silent background refresh
        }
      }, 280);
    };

    try {
      source = new EventSource(eventsUrl);
      source.onmessage = (msg) => {
        let ev: ServerEvent;
        try {
          ev = JSON.parse(msg.data) as ServerEvent;
        } catch {
          return;
        }
        if (ev.type === 'edited_preview_ready') {
          setActiveAlbum((curr) => {
            if (!curr || curr.id !== ev.albumId) return curr;
            let changed = false;
            const nextPhotos = curr.photos.map((p) => {
              if (p.id === ev.photoId && !p.editedPreviewCached) {
                changed = true;
                return { ...p, editedPreviewCached: true };
              }
              return p;
            });
            return changed ? { ...curr, photos: nextPhotos } : curr;
          });
        } else if (ev.type === 'library_changed') {
          if (ev.reason === 'archive_switched') {
            setActiveAlbum(null);
            setSelectedRootId('all');
            setSelectedYear('all');
            setSelectedPublishProfileId(undefined);
            setCompareTarget(null);
            refreshAll(true);
          } else {
            scheduleRefresh(ev.albumId);
          }
        } else if (ev.type === 'devices_changed') {
          setDevices(ev.devices);
        } else if (ev.type === 'job_snapshot') {
          setLiveJobs((prev) => {
            const existingById = new Map(prev.map((j) => [j.jobId, j]));
            const hydrated: LiveJobState[] = ev.jobs.map((snap) => {
              const completedPaths: Record<string, 'done' | 'error'> = {};
              for (const entry of snap.logs) {
                if (entry.path && (entry.status === 'done' || entry.status === 'error')) {
                  completedPaths[entry.path] = entry.status;
                }
              }
              return {
                jobId: snap.jobId,
                kind: snap.kind,
                albumId: snap.albumId,
                status: snap.status,
                phase: snap.phase,
                indeterminate: snap.indeterminate,
                percent: snap.percent,
                currentFile: snap.currentFile,
                completed: snap.completed,
                total: snap.total,
                bytesTransferred: snap.bytesTransferred,
                bytesTotal: snap.bytesTotal,
                speedBps: snap.speedBps,
                etaSeconds: snap.etaSeconds,
                elapsedSeconds: snap.elapsedSeconds,
                currentFileBytes: snap.currentFileBytes,
                currentFileTotal: snap.currentFileTotal,
                currentFilePercent: snap.currentFilePercent,
                message: snap.message,
                logs: snap.logs,
                completedPaths,
              };
            });
            const hydratedIds = new Set(hydrated.map((j) => j.jobId));
            const keepFinished = Array.from(existingById.values()).filter(
              (j) => j.status !== 'running' && !hydratedIds.has(j.jobId),
            );
            return [...hydrated, ...keepFinished];
          });
        } else if (ev.type === 'job_progress') {
          setLiveJobs((prev) => {
            const idx = prev.findIndex((j) => j.jobId === ev.jobId);
            const existing = idx === -1 ? undefined : prev[idx];
            const logs = existing ? existing.logs.slice() : [];
            const completedPaths = existing ? { ...existing.completedPaths } : {};
            if (ev.logEntry) {
              logs.push(ev.logEntry);
              if (logs.length > 200) {
                logs.splice(0, logs.length - 200);
              }
              if (
                ev.logEntry.path &&
                (ev.logEntry.status === 'done' || ev.logEntry.status === 'error')
              ) {
                completedPaths[ev.logEntry.path] = ev.logEntry.status;
              }
            }
            const next: LiveJobState = {
              jobId: ev.jobId,
              kind: ev.kind,
              albumId: ev.albumId,
              status: ev.status,
              phase: ev.phase ?? existing?.phase,
              indeterminate: ev.indeterminate ?? false,
              percent: ev.percent,
              currentFile: ev.currentFile,
              completed: ev.completed,
              total: ev.total,
              bytesTransferred: ev.bytesTransferred ?? existing?.bytesTransferred,
              bytesTotal: ev.bytesTotal ?? existing?.bytesTotal,
              speedBps: ev.speedBps,
              etaSeconds: ev.etaSeconds,
              elapsedSeconds: ev.elapsedSeconds ?? existing?.elapsedSeconds,
              currentFileBytes: ev.currentFileBytes,
              currentFileTotal: ev.currentFileTotal,
              currentFilePercent: ev.currentFilePercent,
              message: ev.message,
              logs,
              completedPaths,
            };
            if (idx === -1) return [...prev, next];
            const copy = prev.slice();
            copy[idx] = next;
            return copy;
          });
        } else if (ev.type === 'job_finished') {
          setLiveJobs((prev) => {
            const idx = prev.findIndex((j) => j.jobId === ev.jobId);
            const isOk = ev.status === 'completed';
            if (idx === -1) {
              return [
                ...prev,
                {
                  jobId: ev.jobId,
                  kind: ev.kind,
                  albumId: ev.albumId,
                  status: ev.status,
                  indeterminate: false,
                  percent: isOk ? 100 : 0,
                  completed: ev.transferredCount ?? 0,
                  total: ev.transferredCount ?? 0,
                  bytesTransferred: ev.bytesTransferred,
                  message: ev.message,
                  logs: [],
                  completedPaths: {},
                  finishedAt: Date.now(),
                  transferredCount: ev.transferredCount,
                  durationMs: ev.durationMs,
                  averageSpeedBps: ev.averageSpeedBps,
                },
              ];
            }
            const copy = prev.slice();
            const existing = copy[idx];
            copy[idx] = {
              ...existing,
              status: ev.status,
              indeterminate: false,
              percent: isOk ? 100 : existing.percent,
              currentFile: undefined,
              currentFileBytes: undefined,
              currentFileTotal: undefined,
              currentFilePercent: undefined,
              etaSeconds: undefined,
              bytesTransferred: ev.bytesTransferred ?? existing.bytesTransferred,
              transferredCount: ev.transferredCount ?? existing.transferredCount,
              durationMs: ev.durationMs,
              averageSpeedBps: ev.averageSpeedBps,
              message: ev.message,
              finishedAt: Date.now(),
            };
            return copy;
          });
          scheduleRefresh(ev.albumId);
        }
      };
    } catch {
      // Ignore if EventSource unavailable
    }

    return () => {
      if (sseRefreshTimerRef.current) clearTimeout(sseRefreshTimerRef.current);
      source?.close();
    };
  }, []);

  const handleCancelJob = useCallback(
    async (jobId: string) => {
      try {
        await api.cancelJob(jobId);
        notify('Cancelling job...', 'success');
      } catch (err) {
        notify(err instanceof Error ? err.message : 'Could not cancel job', 'error');
      }
    },
    [notify],
  );

  const handleDismissJob = useCallback((jobId: string) => {
    setLiveJobs((prev) => prev.filter((j) => j.jobId !== jobId));
  }, []);

  const openAlbum = useCallback(
    async (albumId: string, photoId?: string) => {
      try {
        const detail = await api.getAlbum(albumId);
        setInitialPhotoId(photoId);
        setActiveAlbum(detail);
        setActiveTab('albums');
      } catch (err) {
        notify(err instanceof Error ? err.message : 'Could not open album', 'error');
      }
    },
    [notify],
  );

  const handleBatchMetadata = useCallback(
    async (albumId: string, patch: BatchMetadataPatch) => {
      try {
        const res = await api.batchUpdateMetadata(albumId, patch);
        setActiveAlbum((curr) => {
          if (!curr || curr.id !== albumId) return curr;
          return {
            ...curr,
            photos: curr.photos.map((p) => {
              const updated = res.updatedXmp[p.id];
              return updated ? { ...p, xmp: updated } : p;
            }),
          };
        });
        notify(
          `Updated metadata for ${res.updatedCount} photo${res.updatedCount === 1 ? '' : 's'}.`,
          res.errors.length > 0 ? 'error' : 'success',
        );
      } catch (err) {
        notify(err instanceof Error ? err.message : 'Batch metadata update failed', 'error');
      }
    },
    [notify],
  );

  const handleRatePhoto = useCallback(
    async (albumId: string, photo: PhotoUnit, patch: PhotoRatingPatch) => {
      const prevAlbum = activeAlbum;
      // Optimistic UI update
      setActiveAlbum((curr) => {
        if (!curr || curr.id !== albumId) return curr;
        return {
          ...curr,
          photos: curr.photos.map((p) => {
            if (p.id !== photo.id) return p;
            const prevXmp = p.xmp ?? { keywords: [] };
            return {
              ...p,
              xmp: {
                ...prevXmp,
                ...(patch.rating !== undefined ? { rating: patch.rating ?? 0 } : {}),
                ...(patch.pickFlag !== undefined ? { pickFlag: patch.pickFlag } : {}),
                ...(patch.label !== undefined ? { label: patch.label || undefined } : {}),
              },
            };
          }),
        };
      });

      try {
        const res = await api.ratePhoto(albumId, photo.id, patch);
        setActiveAlbum((curr) => {
          if (!curr || curr.id !== albumId) return curr;
          return {
            ...curr,
            photos: curr.photos.map((p) => (p.id === photo.id ? { ...p, xmp: res.xmp } : p)),
          };
        });
      } catch (err) {
        if (prevAlbum) setActiveAlbum(prevAlbum);
        notify(err instanceof Error ? err.message : 'Failed to update .xmp rating', 'error');
      }
    },
    [activeAlbum, notify],
  );

  const handleDeletePhotos = useCallback(
    async (
      albumId: string,
      photoIds: string[],
      permanent = false,
    ): Promise<DeletePhotosResult | void> => {
      try {
        const res = await api.deletePhotos(albumId, photoIds, permanent);
        if (res.deletedPhotos === 0 && res.errors.length > 0) {
          notify(res.errors[0], 'error');
        } else {
          const actionText = permanent
            ? `Permanently deleted ${res.deletedPhotos} shot${res.deletedPhotos === 1 ? '' : 's'}`
            : `Moved ${res.deletedPhotos} shot${res.deletedPhotos === 1 ? '' : 's'} (${res.deletedFiles} file${res.deletedFiles === 1 ? '' : 's'}, ${formatBytes(res.freedBytes)}) to .eridani/trash.`;
          notify(actionText, res.errors.length > 0 ? 'error' : 'success');
        }
        try {
          const updated = await api.getAlbum(albumId);
          setActiveAlbum((curr) => (curr && curr.id === albumId ? updated : curr));
        } catch {
          // Album refresh will happen via refreshAll
        }
        await refreshAll(true);
        return res;
      } catch (err) {
        notify(err instanceof Error ? err.message : 'Failed to delete photos', 'error');
      }
    },
    [notify, refreshAll],
  );

  const handleRenameAlbum = useCallback(
    async (albumId: string, newFolderName: string) => {
      try {
        const res = await api.renameAlbum(albumId, newFolderName);
        const updated = await api.getAlbum(res.newAlbumId);
        setActiveAlbum(updated);
        await refreshAll(true);
        notify(`Renamed album to "${updated.folderName}".`, 'success');
      } catch (err) {
        notify(err instanceof Error ? err.message : 'Failed to rename album', 'error');
      }
    },
    [notify, refreshAll],
  );

  const handleMovePhotos = useCallback(
    async (albumId: string, photoIds: string[], targetAlbumId: string) => {
      try {
        const res = await api.movePhotos(albumId, photoIds, targetAlbumId);
        if (res.movedPhotos === 0 && res.errors.length > 0) {
          notify(res.errors[0], 'error');
        } else {
          notify(
            `Moved ${res.movedPhotos} shot${res.movedPhotos === 1 ? '' : 's'} (${res.movedFiles} file${res.movedFiles === 1 ? '' : 's'}) to ${res.targetAlbumId}.`,
            res.errors.length > 0 ? 'error' : 'success',
          );
        }
        try {
          const updated = await api.getAlbum(albumId);
          setActiveAlbum((curr) => (curr && curr.id === albumId ? updated : curr));
        } catch {
          // refreshAll handles removal if album emptied
        }
        await refreshAll(true);
      } catch (err) {
        notify(err instanceof Error ? err.message : 'Failed to move photos', 'error');
      }
    },
    [notify, refreshAll],
  );

  const handleSetAlbumCover = useCallback(
    async (albumId: string, photoId: string | null) => {
      try {
        await api.setAlbumCover(albumId, photoId);
        setActiveAlbum((curr) =>
          curr && curr.id === albumId ? { ...curr, coverPhotoId: photoId || undefined } : curr,
        );
        await refreshAll(true);
        notify(photoId ? 'Updated album cover photo.' : 'Reset album cover to default.', 'success');
      } catch (err) {
        notify(err instanceof Error ? err.message : 'Failed to update album cover', 'error');
      }
    },
    [notify, refreshAll],
  );

  const handleOpenArchive = async (req: OpenArchiveRequest) => {
    const res = await api.openArchive(req);
    setConfig(res.config);
    setArchivesOverview(res.archives);
    setSandbox(res.sandbox);
    setActiveAlbum(null);
    setSelectedRootId('all');
    setSelectedYear('all');
    setSelectedPublishProfileId(undefined);
    setCompareTarget(null);
    setActiveTab('albums');
    setShowArchiveLauncher(false);
    setLoading(true);
    await refreshAll(true);
    notify(`Opened archive "${res.config.archiveName || res.config.localRoot}".`, 'success');
  };

  const handleLaunchSandbox = async () => {
    setLaunchingSandbox(true);
    try {
      const res = await api.initSandbox();
      if (res.archives) setArchivesOverview(res.archives);
      setActiveAlbum(null);
      setSelectedRootId('all');
      setSelectedYear('all');
      setSelectedPublishProfileId(undefined);
      setCompareTarget(null);
      setShowArchiveLauncher(false);
      await refreshAll(true);
      setActiveTab('albums');
      notify('Local Sandbox initialized with sample roots, multi-editor sidecars, and SD card.', 'success');
    } catch (err) {
      notify(err instanceof Error ? err.message : 'Sandbox creation failed', 'error');
    } finally {
      setLaunchingSandbox(false);
    }
  };

  const handlePushAlbum = async (albumId: string) => {
    setBusyAction(`push:${albumId}`);
    try {
      const job = await api.pushAlbum(albumId);
      if (job.status === 'failed') {
        notify(job.message, 'error');
      } else {
        notify(job.message, 'success');
      }
      await refreshAll(false);
      if (activeAlbum?.id === albumId) {
        const updated = await api.getAlbum(albumId);
        setActiveAlbum(updated);
      }
    } catch (err) {
      notify(err instanceof Error ? err.message : 'Push failed', 'error');
    } finally {
      setBusyAction(null);
    }
  };

  const handlePullAlbum = async (albumId: string) => {
    setBusyAction(`pull:${albumId}`);
    try {
      const job = await api.pullAlbum(albumId);
      if (job.status === 'failed') {
        notify(job.message, 'error');
      } else {
        notify(job.message, 'success');
      }
      await refreshAll(false);
      if (activeAlbum?.id === albumId) {
        const updated = await api.getAlbum(albumId);
        setActiveAlbum(updated);
      }
    } catch (err) {
      notify(err instanceof Error ? err.message : 'Pull failed', 'error');
    } finally {
      setBusyAction(null);
    }
  };

  const handleOffloadAlbum = async (albumId: string) => {
    setBusyAction(`offload:${albumId}`);
    try {
      const job = await api.offloadAlbum(albumId);
      if (job.status === 'failed') {
        notify(job.message, 'error');
      } else {
        notify(job.message, 'success');
      }
      await refreshAll(false);
      if (activeAlbum?.id === albumId) {
        const updated = await api.getAlbum(albumId).catch(() => null);
        setActiveAlbum(updated);
      }
    } catch (err) {
      notify(err instanceof Error ? err.message : 'Offload failed', 'error');
    } finally {
      setBusyAction(null);
    }
  };

  const handleRenderEditedPreviews = useCallback(
    async (albumId: string) => {
      setBusyAction(`render:${albumId}`);
      try {
        const res = await api.renderAlbumPreviews(albumId);
        if (res.cancelled) {
          notify(
            `Cancelled preview render after ${res.renderedCount} photo(s).`,
            'error',
          );
        } else if (res.failedCount > 0) {
          notify(
            `Rendered ${res.renderedCount} preview(s) (${res.failedCount} failed, ${res.skippedCount} cached).`,
            'error',
          );
        } else {
          notify(
            `Rendered ${res.renderedCount} edited preview(s) (${res.skippedCount} already cached).`,
            'success',
          );
        }
        if (activeAlbumIdRef.current === albumId) {
          const updated = await api.getAlbum(albumId).catch(() => null);
          if (updated && activeAlbumIdRef.current === albumId) {
            setActiveAlbum(updated);
          }
        }
      } catch (err) {
        notify(
          err instanceof Error ? err.message : 'Failed to render edited previews',
          'error',
        );
      } finally {
        setBusyAction(null);
      }
    },
    [notify],
  );

  const handleMarkPhotoPreviewCached = useCallback((albumId: string, photoId: string) => {
    setActiveAlbum((curr) => {
      if (!curr || curr.id !== albumId) return curr;
      let changed = false;
      const nextPhotos = curr.photos.map((p) => {
        if (p.id === photoId && !p.editedPreviewCached) {
          changed = true;
          return { ...p, editedPreviewCached: true };
        }
        return p;
      });
      return changed ? { ...curr, photos: nextPhotos } : curr;
    });
  }, []);

  const handleOpenExternal = async (
    albumId: string,
    action: 'editor' | 'file_manager',
    filename?: string,
  ) => {
    try {
      const res = await api.openInApp(albumId, action, filename);
      notify(res.message, res.ok ? 'success' : 'error');
    } catch (err) {
      notify(err instanceof Error ? err.message : 'Could not open target', 'error');
    }
  };

  const cloudLabel = config?.cloudLabel?.trim() || 'Cloud Storage';
  const publishLabel = publishOverview?.activeProfileName || config?.publishProfiles?.[0]?.name || 'Published Gallery';

  const handleAddToCollection = useCallback(
    async (collectionId: string, items: ExportPhotoItem[]) => {
      try {
        const res = await api.addCollectionItems(collectionId, items);
        const colRes = await api.listCollections().catch(() => null);
        if (colRes) setCollections(colRes.collections);
        notify(
          res.addedCount > 0
            ? `Added ${res.addedCount} photo(s) to "${res.collection.name}".`
            : `All selected photo(s) are already in "${res.collection.name}".`,
          'success',
        );
      } catch (err) {
        notify(err instanceof Error ? err.message : 'Failed to add to collection', 'error');
      }
    },
    [notify],
  );

  const handleCreateCollectionAndAdd = useCallback(
    async (name: string, items: ExportPhotoItem[]) => {
      try {
        const created = await api.createCollection(name);
        const res = await api.addCollectionItems(created.id, items);
        const colRes = await api.listCollections().catch(() => null);
        if (colRes) setCollections(colRes.collections);
        notify(`Created "${created.name}" and added ${res.addedCount} photo(s).`, 'success');
      } catch (err) {
        notify(err instanceof Error ? err.message : 'Failed to create collection', 'error');
      }
    },
    [notify],
  );

  const pageMeta = (() => {
    if (activeTab === 'albums' && activeAlbum) {
      return {
        title: activeAlbum.title,
        subtitle: `${activeAlbum.rootLabel}${activeAlbum.year ? ` · ${activeAlbum.year}` : ''}`,
      };
    }
    if (activeTab === 'albums') {
      const activeRoot =
        selectedRootId === 'all'
          ? null
          : config?.roots.find((r) => r.id === selectedRootId);
      const scope =
        selectedRootId === 'all'
          ? 'All Archive Roots'
          : `${activeRoot?.label ?? selectedRootId} Archive`;
      return {
        title: 'Photo Archive',
        subtitle: `${scope}${selectedYear !== 'all' ? ` · ${selectedYear}` : ''}`,
      };
    }
    if (activeTab === 'collections') {
      return {
        title: 'Collections',
        subtitle: 'Portable cross-album portfolios & client sets stored in .eridani/collections.json',
      };
    }
    if (activeTab === 'search') {
      return {
        title: 'Cross-Album Search',
        subtitle: 'Instant metadata, keyword, camera, rating, and media search backed by a rebuildable index',
      };
    }
    if (activeTab === 'storage') {
      return {
        title: 'Storage & Reclamation',
        subtitle: `Inspect local SSD footprint, ${cloudLabel} archive usage, and safely reclaim space with offline proxies`,
      };
    }
    if (activeTab === 'ingest') {
      return {
        title: 'Camera Ingest',
        subtitle: 'Copy RAW + JPEG pairs from connected cameras or SD cards to your local workspace',
      };
    }
    if (activeTab === 'sync') {
      return {
        title: cloudLabel,
        subtitle: 'Inspect diffs, sync edits, pull archived shoots, and safely offload local copies',
      };
    }
    if (activeTab === 'publish') {
      return {
        title: 'Publish Gallery',
        subtitle: 'One-way web JPEG export with automatic stale-edit detection',
      };
    }
    return {
      title: 'Settings',
      subtitle: 'Configure local workspace, cloud storage, published gallery, and editor',
    };
  })();

  const publishPendingCount =
    publishOverview?.albums.filter(
      (a) => a.enabled && (a.status === 'unpublished' || a.status === 'stale'),
    ).length ?? 0;

  return (
    <div className="app-shell">
      <Sidebar
        activeTab={activeTab}
        onSelectTab={(tab) => {
          setActiveTab(tab);
          if (tab !== 'albums') setActiveAlbum(null);
        }}
        albums={albums}
        collectionsCount={collections.length}
        devices={devices}
        publishPendingCount={publishPendingCount}
        selectedRootId={selectedRootId}
        onSelectRoot={(rootId) => {
          setSelectedRootId(rootId);
          setActiveAlbum(null);
        }}
        selectedYear={selectedYear}
        onSelectYear={(y) => {
          setSelectedYear(y);
          setActiveAlbum(null);
        }}
        cloudReachable={cloudReachable}
        cloudLabel={cloudLabel}
        config={config}
        archivesOverview={archivesOverview}
        onSwitchArchive={(path) => {
          handleOpenArchive({ path }).catch((err) => {
            notify(err instanceof Error ? err.message : 'Failed to switch archive', 'error');
          });
        }}
        onOpenArchiveLauncher={() => {
          api.listArchives().then(setArchivesOverview).catch(() => {});
          setShowArchiveLauncher(true);
        }}
      />

      <main className="main-content">
        <header className="topbar">
          <div className="topbar-title-group">
            <h1 className="page-title">
              {pageMeta.title}
              {config?.sandboxActive && (
                <span className="badge badge-out_of_sync" style={{ fontSize: 11 }}>
                  Sandbox Mode
                </span>
              )}
            </h1>
            <p className="page-subtitle">{pageMeta.subtitle}</p>
          </div>

          <div className="topbar-actions">
            {activeTab === 'settings' && (
              <a
                className="btn btn-sm"
                href={docsUrl('/guide/getting-started')}
                target="_blank"
                rel="noopener noreferrer"
              >
                <BookOpen size={14} />
                User Manual
              </a>
            )}
            <button
              id="btn-global-refresh"
              className="btn btn-sm"
              onClick={() => refreshAll(true)}
            >
              <RefreshCw size={14} />
              Rescan
            </button>
          </div>
        </header>

        <LiveJobBar jobs={liveJobs} onCancel={handleCancelJob} onDismiss={handleDismissJob} />

        <div className="scroll-body" ref={scrollBodyRef}>
          <Suspense
            fallback={
              <div className="empty-state">
                <p>Loading view…</p>
              </div>
            }
          >
          {loading ? (
            <div className="empty-state">
              <h2>Scanning archive...</h2>
              <p>Reading local folders and checking cloud storage status.</p>
            </div>
          ) : activeTab === 'albums' ? (
            activeAlbum ? (
              <PhotoGrid
                album={activeAlbum}
                allAlbums={albums}
                collections={collections}
                localRoot={config?.localRoot}
                scrollContainerRef={scrollBodyRef}
                initialPhotoId={initialPhotoId}
                onInitialPhotoConsumed={() => setInitialPhotoId(undefined)}
                onBack={() => setActiveAlbum(null)}
                onOpenEditor={(id, file) => handleOpenExternal(id, 'editor', file)}
                onRevealFileManager={(id, file) => handleOpenExternal(id, 'file_manager', file)}
                onPushAlbum={handlePushAlbum}
                onPullAlbum={handlePullAlbum}
                onOffloadAlbum={handleOffloadAlbum}
                onCompareAlbum={(id, title) => setCompareTarget({ albumId: id, title })}
                onRatePhoto={handleRatePhoto}
                onBatchUpdateMetadata={handleBatchMetadata}
                onDeletePhotos={handleDeletePhotos}
                onRenameAlbum={handleRenameAlbum}
                onMovePhotos={handleMovePhotos}
                onSetAlbumCover={handleSetAlbumCover}
                onAddToCollection={handleAddToCollection}
                onCreateCollectionAndAdd={handleCreateCollectionAndAdd}
                onNotify={notify}
                onExportCompleted={() => void refreshAll(false)}
                onRenderEditedPreviews={handleRenderEditedPreviews}
                onEditedPreviewCached={handleMarkPhotoPreviewCached}
                busyAction={busyAction}
              />
            ) : (
              <AlbumGrid
                albums={albums}
                selectedRootId={selectedRootId}
                selectedYear={selectedYear}
                onOpenAlbum={(id) => openAlbum(id)}
                onLaunchSandbox={handleLaunchSandbox}
                onGoSettings={() => setActiveTab('settings')}
                launchingSandbox={launchingSandbox}
              />
            )
          ) : activeTab === 'collections' ? (
            <CollectionsView
              collections={collections}
              localRoot={config?.localRoot}
              onRefreshCollections={async () => {
                const res = await api.listCollections().catch(() => null);
                if (res) setCollections(res.collections);
              }}
              onOpenAlbum={(albId, photoId) => openAlbum(albId, photoId)}
              onOpenEditor={(id, file) => handleOpenExternal(id, 'editor', file)}
              onRevealFileManager={(id, file) => handleOpenExternal(id, 'file_manager', file)}
              onRatePhoto={handleRatePhoto}
              onBatchUpdateMetadata={handleBatchMetadata}
              onNotify={notify}
            />
          ) : activeTab === 'search' ? (
            <SearchView
              roots={config?.roots ?? []}
              onOpenPhoto={(albId, photoId) => openAlbum(albId, photoId)}
              onNotify={notify}
            />
          ) : activeTab === 'storage' ? (
            <StorageView
              cloudLabel={cloudLabel}
              onOpenAlbum={(id) => openAlbum(id)}
              onRefreshArchive={() => refreshAll(true)}
              onNotify={notify}
            />
          ) : activeTab === 'ingest' ? (
            <IngestView
              config={config}
              devices={devices}
              onRefreshDevices={async () => {
                const res = await api.listDevices();
                setDevices(res.devices);
              }}
              onIngestComplete={() => {
                refreshAll(false);
              }}
              onOpenAlbum={openAlbum}
              onNotify={notify}
            />
          ) : activeTab === 'sync' ? (
            <SyncView
              albums={albums}
              cloudReachable={cloudReachable}
              cloudError={cloudError}
              cloudLabel={cloudLabel}
              liveJobs={liveJobs}
              onCancelJob={handleCancelJob}
              onRefresh={() => refreshAll(true)}
              onPushAlbum={handlePushAlbum}
              onPullAlbum={handlePullAlbum}
              onOffloadAlbum={handleOffloadAlbum}
              onCompareAlbum={(id, title) => setCompareTarget({ albumId: id, title })}
              onOpenAlbum={openAlbum}
              busyAction={busyAction}
              onNotify={notify}
            />
          ) : activeTab === 'publish' ? (
            <PublishView
              overview={publishOverview}
              publishLabel={publishLabel}
              selectedProfileId={selectedPublishProfileId}
              onSelectProfile={async (profileId) => {
                setSelectedPublishProfileId(profileId);
                const next = await api.getPublishStatus(profileId).catch(() => null);
                if (next) setPublishOverview(next);
              }}
              onRefresh={() => refreshAll(true, selectedPublishProfileId)}
              onOpenAlbum={openAlbum}
              onGoSettings={() => setActiveTab('settings')}
              onNotify={notify}
            />
          ) : (
            <SettingsView
              config={config}
              sandbox={sandbox}
              onConfigSaved={async (saved) => {
                setConfig(saved);
                await refreshAll(true);
              }}
              onOpenArchiveLauncher={() => {
                api.listArchives().then(setArchivesOverview).catch(() => {});
                setShowArchiveLauncher(true);
              }}
              onLaunchSandbox={handleLaunchSandbox}
              launchingSandbox={launchingSandbox}
              onNotify={notify}
            />
          )}
          </Suspense>
        </div>
      </main>

      {compareTarget && (
        <Suspense fallback={null}>
          <SyncCompareModal
            albumId={compareTarget.albumId}
            albumTitle={compareTarget.title}
            cloudLabel={cloudLabel}
            onClose={() => setCompareTarget(null)}
            onResolved={async () => {
              await refreshAll(true);
              if (activeAlbumIdRef.current === compareTarget.albumId) {
                const updated = await api.getAlbum(compareTarget.albumId).catch(() => null);
                if (updated) setActiveAlbum(updated);
              }
            }}
            onNotify={notify}
          />
        </Suspense>
      )}

      {showArchiveLauncher && archivesOverview && (
        <ArchiveLauncher
          overview={archivesOverview}
          canDismiss={Boolean(config)}
          onClose={() => setShowArchiveLauncher(false)}
          onOpenArchive={handleOpenArchive}
          onLaunchSandbox={handleLaunchSandbox}
          onOverviewChanged={setArchivesOverview}
          onNotify={notify}
          launchingSandbox={launchingSandbox}
        />
      )}

      {toast && (
        <div className={`toast ${toast.kind}`} role="status">
          {toast.message}
        </div>
      )}
    </div>
  );
}
