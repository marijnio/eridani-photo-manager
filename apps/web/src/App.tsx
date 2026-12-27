import { useCallback, useEffect, useRef, useState } from 'react';
import { RefreshCw } from 'lucide-react';
import {
  AlbumDetail,
  AlbumSummary,
  AppConfig,
  IngestDevice,
  PhotoCategory,
  PublishOverview,
  SandboxStatus,
} from '@eridani/shared';
import { api } from './api/client';
import { ActiveTab, Sidebar } from './components/Sidebar';
import { AlbumGrid } from './components/AlbumGrid';
import { PhotoGrid } from './components/PhotoGrid';
import { IngestView } from './components/IngestView';
import { SyncView } from './components/SyncView';
import { PublishView } from './components/PublishView';
import { SettingsView } from './components/SettingsView';

interface ToastState {
  message: string;
  kind: 'success' | 'error';
}

export function App() {
  const scrollBodyRef = useRef<HTMLDivElement>(null);
  const [activeTab, setActiveTab] = useState<ActiveTab>('albums');
  const [config, setConfig] = useState<AppConfig | null>(null);
  const [sandbox, setSandbox] = useState<SandboxStatus | null>(null);
  const [albums, setAlbums] = useState<AlbumSummary[]>([]);
  const [nasReachable, setNasReachable] = useState(false);
  const [nasError, setNasError] = useState<string | undefined>();
  const [devices, setDevices] = useState<IngestDevice[]>([]);
  const [publishOverview, setPublishOverview] = useState<PublishOverview | null>(null);

  const [selectedCategory, setSelectedCategory] = useState<PhotoCategory | 'all'>('all');
  const [selectedYear, setSelectedYear] = useState<string | 'all'>('all');
  const [activeAlbum, setActiveAlbum] = useState<AlbumDetail | null>(null);

  const [loading, setLoading] = useState(true);
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [launchingSandbox, setLaunchingSandbox] = useState(false);
  const [toast, setToast] = useState<ToastState | null>(null);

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

  const refreshAll = useCallback(async () => {
    try {
      const [cfgRes, albRes, devRes, pubRes] = await Promise.all([
        api.getConfig(),
        api.listAlbums(),
        api.listDevices(),
        api.getPublishStatus().catch(() => null),
      ]);
      setConfig(cfgRes.config);
      setSandbox(cfgRes.sandbox);
      setAlbums(albRes.albums);
      setNasReachable(albRes.nasReachable);
      setNasError(albRes.nasError);
      setDevices(devRes.devices);
      if (pubRes) setPublishOverview(pubRes);
    } catch (err) {
      notify(err instanceof Error ? err.message : 'Failed to load workspace', 'error');
    } finally {
      setLoading(false);
    }
  }, [notify]);

  useEffect(() => {
    refreshAll();
  }, [refreshAll]);

  const openAlbum = useCallback(
    async (albumId: string) => {
      try {
        const detail = await api.getAlbum(albumId);
        setActiveAlbum(detail);
        setActiveTab('albums');
      } catch (err) {
        notify(err instanceof Error ? err.message : 'Could not open album', 'error');
      }
    },
    [notify],
  );

  const handleLaunchSandbox = async () => {
    setLaunchingSandbox(true);
    try {
      await api.initSandbox();
      setActiveAlbum(null);
      await refreshAll();
      setActiveTab('albums');
      notify('Local Sandbox initialized with sample albums, RapidRAW sidecars, and SD card.', 'success');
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
      await refreshAll();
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
      await refreshAll();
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
      await refreshAll();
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

  const handleOpenExternal = async (
    albumId: string,
    action: 'rapidraw' | 'finder',
    filename?: string,
  ) => {
    try {
      const res = await api.openInApp(albumId, action, filename);
      notify(res.message, res.ok ? 'success' : 'error');
    } catch (err) {
      notify(err instanceof Error ? err.message : 'Could not open target', 'error');
    }
  };

  const pageMeta = (() => {
    if (activeTab === 'albums' && activeAlbum) {
      return {
        title: activeAlbum.title,
        subtitle: `${activeAlbum.category} · ${activeAlbum.year}`,
      };
    }
    if (activeTab === 'albums') {
      const scope =
        selectedCategory === 'all'
          ? 'All Archive Roots'
          : `${selectedCategory} Archive`;
      return {
        title: 'Photo Archive',
        subtitle: `${scope}${selectedYear !== 'all' ? ` · ${selectedYear}` : ''}`,
      };
    }
    if (activeTab === 'ingest') {
      return {
        title: 'Camera Ingest',
        subtitle: 'Copy RAW + JPEG pairs from connected SD cards to your Mac workspace',
      };
    }
    if (activeTab === 'sync') {
      return {
        title: 'Synology NAS Sync',
        subtitle: 'Inspect rsync diffs, push edits, pull archived shoots, and safely offload from Mac',
      };
    }
    if (activeTab === 'publish') {
      return {
        title: 'Publish to Synology Photos',
        subtitle: 'One-way web JPEG export via RapidRAW CLI with automatic stale-edit detection',
      };
    }
    return {
      title: 'Settings',
      subtitle: 'Configure local archive paths, Synology SSH + rsync, and RapidRAW',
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
        devices={devices}
        publishPendingCount={publishPendingCount}
        selectedCategory={selectedCategory}
        onSelectCategory={(cat) => {
          setSelectedCategory(cat);
          setActiveAlbum(null);
        }}
        selectedYear={selectedYear}
        onSelectYear={(y) => {
          setSelectedYear(y);
          setActiveAlbum(null);
        }}
        nasReachable={nasReachable}
        config={config}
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
            <button id="btn-global-refresh" className="btn btn-sm" onClick={() => refreshAll()}>
              <RefreshCw size={14} />
              Rescan
            </button>
          </div>
        </header>

        <div className="scroll-body" ref={scrollBodyRef}>
          {loading ? (
            <div className="empty-state">
              <h2>Scanning archive...</h2>
              <p>Reading local folders and checking Synology NAS status.</p>
            </div>
          ) : activeTab === 'albums' ? (
            activeAlbum ? (
              <PhotoGrid
                album={activeAlbum}
                onBack={() => setActiveAlbum(null)}
                onOpenRapidRaw={(id, file) => handleOpenExternal(id, 'rapidraw', file)}
                onRevealFinder={(id, file) => handleOpenExternal(id, 'finder', file)}
                onPushAlbum={handlePushAlbum}
                onPullAlbum={handlePullAlbum}
                onOffloadAlbum={handleOffloadAlbum}
                busyAction={busyAction}
              />
            ) : (
              <AlbumGrid
                albums={albums}
                selectedCategory={selectedCategory}
                selectedYear={selectedYear}
                onOpenAlbum={openAlbum}
                onLaunchSandbox={handleLaunchSandbox}
                onGoSettings={() => setActiveTab('settings')}
                launchingSandbox={launchingSandbox}
              />
            )
          ) : activeTab === 'ingest' ? (
            <IngestView
              devices={devices}
              onRefreshDevices={async () => {
                const res = await api.listDevices();
                setDevices(res.devices);
              }}
              onIngestComplete={() => {
                refreshAll();
              }}
              onOpenAlbum={openAlbum}
              onNotify={notify}
            />
          ) : activeTab === 'sync' ? (
            <SyncView
              albums={albums}
              nasReachable={nasReachable}
              nasError={nasError}
              onRefresh={refreshAll}
              onPushAlbum={handlePushAlbum}
              onPullAlbum={handlePullAlbum}
              onOffloadAlbum={handleOffloadAlbum}
              onOpenAlbum={openAlbum}
              busyAction={busyAction}
              onNotify={notify}
            />
          ) : activeTab === 'publish' ? (
            <PublishView
              overview={publishOverview}
              onRefresh={refreshAll}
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
                await refreshAll();
              }}
              onLaunchSandbox={handleLaunchSandbox}
              launchingSandbox={launchingSandbox}
              onNotify={notify}
            />
          )}
        </div>
      </main>

      {toast && (
        <div className={`toast ${toast.kind}`} role="status">
          {toast.message}
        </div>
      )}
    </div>
  );
}
