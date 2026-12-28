import { RefObject, useEffect, useMemo, useRef, useState } from 'react';
import { useVirtualizer } from '@tanstack/react-virtual';
import {
  ArrowLeft,
  CloudDownload,
  CloudUpload,
  ExternalLink,
  FolderOpen,
  GitCompareArrows,
  HardDrive,
  Sparkles,
} from 'lucide-react';
import { AlbumDetail, PhotoRatingPatch, PhotoUnit } from '@eridani/shared';
import { resolveMediaUrl } from '../api/client';
import { formatBytes, getFileManagerLabel } from '../utils/format';
import { SyncBadge } from './AlbumGrid';
import { Lightbox } from './Lightbox';

interface PhotoGridProps {
  album: AlbumDetail;
  scrollContainerRef?: RefObject<HTMLDivElement | null>;
  onBack: () => void;
  onOpenEditor: (albumId: string, filename?: string) => void;
  onRevealFileManager: (albumId: string, filename?: string) => void;
  onPushAlbum: (albumId: string) => void;
  onPullAlbum: (albumId: string) => void;
  onOffloadAlbum: (albumId: string) => void;
  onCompareAlbum?: (albumId: string, albumTitle?: string) => void;
  onRatePhoto: (albumId: string, photo: PhotoUnit, patch: PhotoRatingPatch) => void;
  onRenderEditedPreviews?: (albumId: string) => void;
  onEditedPreviewCached?: (albumId: string, photoId: string) => void;
  busyAction: string | null;
}

type PhotoFilter = 'all' | 'edited' | 'picks' | 'raw';

const GRID_GAP = 14;
const MIN_TILE_WIDTH = 220;
const ESTIMATED_ROW_HEIGHT = 235;

export function PhotoGrid({
  album,
  scrollContainerRef,
  onBack,
  onOpenEditor,
  onRevealFileManager,
  onPushAlbum,
  onPullAlbum,
  onOffloadAlbum,
  onCompareAlbum,
  onRatePhoto,
  onRenderEditedPreviews,
  onEditedPreviewCached,
  busyAction,
}: PhotoGridProps) {
  const [filter, setFilter] = useState<PhotoFilter>('all');
  const [lightboxIndex, setLightboxIndex] = useState<number | null>(null);
  const gridContainerRef = useRef<HTMLDivElement>(null);
  const [containerWidth, setContainerWidth] = useState(960);
  const editorName = album.editorCli?.editorName || 'Editor';

  useEffect(() => {
    const el = gridContainerRef.current;
    if (!el) return;
    const updateWidth = () => {
      if (el.clientWidth > 0) setContainerWidth(el.clientWidth);
    };
    updateWidth();
    const ro = new ResizeObserver(updateWidth);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const uncachedEditedCount = useMemo(
    () =>
      album.photos.filter(
        (p) => p.hasEdits && !p.editedPreviewCached && p.location !== 'cloud',
      ).length,
    [album.photos],
  );

  const visiblePhotos = useMemo(() => {
    return album.photos.filter((p) => {
      if (filter === 'edited') return p.hasEdits;
      if (filter === 'picks') return p.xmp?.pickFlag === 'pick' || (p.xmp?.rating ?? 0) >= 4;
      if (filter === 'raw') return Boolean(p.rawFile);
      return true;
    });
  }, [album.photos, filter]);

  const colCount = Math.max(
    1,
    Math.floor((containerWidth + GRID_GAP) / (MIN_TILE_WIDTH + GRID_GAP)),
  );
  const rowCount = Math.ceil(visiblePhotos.length / colCount);

  const rowVirtualizer = useVirtualizer({
    count: rowCount,
    getScrollElement: () => scrollContainerRef?.current ?? null,
    estimateSize: () => ESTIMATED_ROW_HEIGHT,
    overscan: 4,
  });

  const formatLabel = (p: PhotoUnit): string => {
    if (p.rawFile && p.jpegFile) return 'DNG + JPG';
    if (p.rawFile) return p.rawFile.name.split('.').pop()?.toUpperCase() || 'RAW';
    if (p.jpegFile) return 'JPG';
    return p.otherImageFile?.name.split('.').pop()?.toUpperCase() || 'IMG';
  };

  return (
    <div>
      <div
        style={{
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'space-between',
          gap: 14,
          marginBottom: 18,
          flexWrap: 'wrap',
        }}
      >
        <div style={{ display: 'flex', alignItems: 'center', gap: 12 }}>
          <button id="btn-back-albums" className="btn btn-sm" onClick={onBack}>
            <ArrowLeft size={14} />
            Albums
          </button>
          <div>
            <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
              <h2 style={{ margin: 0, fontSize: 18, letterSpacing: '-0.02em' }}>{album.title}</h2>
              <SyncBadge status={album.syncStatus} />
            </div>
            <div className="mono" style={{ fontSize: 12, color: 'var(--text-muted)', marginTop: 2 }}>
              {album.id} · {album.photos.length} shots · {formatBytes(album.hasLocal ? album.localBytes : album.cloudBytes)}
            </div>
          </div>
        </div>

        <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
          {album.hasLocal && (
            <>
              <button
                className="btn btn-sm"
                onClick={() => onOpenEditor(album.id)}
              >
                <ExternalLink size={14} />
                Open in {editorName}
              </button>
              <button
                className="btn btn-sm"
                onClick={() => onRevealFileManager(album.id)}
              >
                <FolderOpen size={14} />
                {getFileManagerLabel()}
              </button>
              {album.editorCli?.available && uncachedEditedCount > 0 && onRenderEditedPreviews && (
                <button
                  id="btn-album-render-edits"
                  className="btn btn-sm"
                  disabled={busyAction !== null}
                  onClick={() => onRenderEditedPreviews(album.id)}
                >
                  <Sparkles size={14} />
                  {busyAction === `render:${album.id}`
                    ? 'Rendering…'
                    : `Render Edits (${uncachedEditedCount})`}
                </button>
              )}
            </>
          )}

          {album.hasLocal && album.hasCloud && onCompareAlbum && album.syncStatus !== 'conflict' && (
            <button
              id="btn-album-compare"
              className="btn btn-sm"
              onClick={() => onCompareAlbum(album.id, album.title)}
            >
              <GitCompareArrows size={14} />
              Compare
            </button>
          )}

          {album.syncStatus === 'conflict' && onCompareAlbum && (
            <button
              id="btn-album-resolve"
              className="btn btn-danger btn-sm"
              onClick={() => onCompareAlbum(album.id, album.title)}
            >
              <GitCompareArrows size={14} />
              Resolve Conflicts
            </button>
          )}

          {(album.syncStatus === 'local_only' || album.syncStatus === 'local_ahead') && (
            <button
              id="btn-album-push"
              className="btn btn-primary btn-sm"
              disabled={busyAction !== null}
              onClick={() => onPushAlbum(album.id)}
            >
              <CloudUpload size={14} />
              {busyAction === `push:${album.id}` ? 'Syncing...' : 'Sync to Cloud'}
            </button>
          )}

          {(album.syncStatus === 'cloud_only' || album.syncStatus === 'cloud_ahead') && (
            <button
              id="btn-album-pull"
              className="btn btn-primary btn-sm"
              disabled={busyAction !== null}
              onClick={() => onPullAlbum(album.id)}
            >
              <CloudDownload size={14} />
              {busyAction === `pull:${album.id}` ? 'Pulling...' : 'Pull to Local'}
            </button>
          )}

          {album.syncStatus === 'synced' && album.hasLocal && (
            <button
              id="btn-album-offload"
              className="btn btn-sm"
              disabled={busyAction !== null}
              onClick={() => onOffloadAlbum(album.id)}
            >
              <HardDrive size={14} />
              {busyAction === `offload:${album.id}` ? 'Verifying...' : 'Offload Local'}
            </button>
          )}
        </div>
      </div>

      <div className="filter-bar">
        <div className="segmented">
          {(
            [
              ['all', `All (${album.photos.length})`],
              ['edited', `Edited (${album.editedCount})`],
              ['picks', 'Picks / 4★+'],
              ['raw', `RAW (${album.rawCount})`],
            ] as [PhotoFilter, string][]
          ).map(([key, label]) => (
            <button
              key={key}
              className={filter === key ? 'active' : ''}
              onClick={() => setFilter(key)}
            >
              {label}
            </button>
          ))}
        </div>

        <div style={{ fontSize: 12, color: 'var(--text-muted)' }}>
          RAW + JPEG + edit sidecars + <span className="mono">.xmp</span> grouped per shot
        </div>
      </div>

      <div ref={gridContainerRef} style={{ width: '100%' }}>
        {visiblePhotos.length === 0 ? (
          <div className="empty-state" style={{ marginTop: 24 }}>
            <h2>No photos match this filter</h2>
            <p>Switch back to All to see every photo in this album.</p>
          </div>
        ) : (
          <div
            style={{
              height: `${rowVirtualizer.getTotalSize()}px`,
              width: '100%',
              position: 'relative',
            }}
          >
            {rowVirtualizer.getVirtualItems().map((virtualRow) => {
              const startIdx = virtualRow.index * colCount;
              const rowPhotos = visiblePhotos.slice(startIdx, startIdx + colCount);
              return (
                <div
                  key={virtualRow.key}
                  data-index={virtualRow.index}
                  ref={rowVirtualizer.measureElement}
                  style={{
                    position: 'absolute',
                    top: 0,
                    left: 0,
                    width: '100%',
                    transform: `translateY(${virtualRow.start}px)`,
                    paddingBottom: `${GRID_GAP}px`,
                    display: 'grid',
                    gridTemplateColumns: `repeat(${colCount}, minmax(0, 1fr))`,
                    gap: `${GRID_GAP}px`,
                  }}
                >
                  {rowPhotos.map((photo, offset) => {
                    const idx = startIdx + offset;
                    const thumbSrc =
                      photo.editedPreviewCached && photo.editedThumbnailUrl
                        ? resolveMediaUrl(`${photo.editedThumbnailUrl}&variant=grid`)
                        : resolveMediaUrl(photo.thumbnailUrl);
                    return (
                      <div
                        key={photo.id}
                        className={`photo-tile ${photo.xmp?.pickFlag === 'reject' ? 'rejected' : ''}`}
                      >
                        <div className="photo-thumb-wrap" onClick={() => setLightboxIndex(idx)}>
                          {thumbSrc ? (
                            <img src={thumbSrc} alt={photo.displayName} loading="lazy" />
                          ) : (
                            <div className="album-cover-empty">
                              <HardDrive size={18} />
                              <span>Cloud Only</span>
                            </div>
                          )}

                          <div className="photo-overlay-top">
                            <span className="format-pill">{formatLabel(photo)}</span>
                            {photo.hasEdits && <span className="edited-pill">Edited</span>}
                          </div>
                        </div>

                        <div className="photo-tile-foot">
                          <div style={{ minWidth: 0 }}>
                            <div className="photo-name" title={photo.displayName}>
                              {photo.displayName}
                            </div>
                            <div className="photo-sub">
                              <span className="mono">{formatBytes(photo.totalBytes)}</span>
                              {photo.xmp?.rating && photo.xmp.rating > 0 ? (
                                <span className="stars">{'★'.repeat(photo.xmp.rating)}</span>
                              ) : null}
                              {photo.xmp?.pickFlag === 'pick' && (
                                <span style={{ color: 'var(--status-synced)' }}>Pick</span>
                              )}
                              {photo.xmp?.pickFlag === 'reject' && (
                                <span style={{ color: 'var(--status-danger)' }}>Rejected</span>
                              )}
                            </div>
                          </div>

                          {photo.location !== 'cloud' && (
                            <button
                              className="btn btn-ghost btn-sm"
                              title={`Open in ${editorName}`}
                              onClick={() =>
                                onOpenEditor(
                                  album.id,
                                  photo.rawFile?.name ?? photo.jpegFile?.name ?? photo.otherImageFile?.name,
                                )
                              }
                            >
                              <ExternalLink size={13} />
                            </button>
                          )}
                        </div>
                      </div>
                    );
                  })}
                </div>
              );
            })}
          </div>
        )}
      </div>

      {lightboxIndex !== null && (
        <Lightbox
          photos={visiblePhotos}
          index={lightboxIndex}
          editorCli={album.editorCli}
          onChangeIndex={setLightboxIndex}
          onClose={() => setLightboxIndex(null)}
          onOpenEditor={(p) =>
            onOpenEditor(album.id, p.rawFile?.name ?? p.jpegFile?.name ?? p.otherImageFile?.name)
          }
          onRevealFileManager={(p) =>
            onRevealFileManager(album.id, p.rawFile?.name ?? p.jpegFile?.name ?? p.otherImageFile?.name)
          }
          onRatePhoto={(p, patch) => onRatePhoto(album.id, p, patch)}
          onEditedPreviewCached={(photoId) => onEditedPreviewCached?.(album.id, photoId)}
        />
      )}
    </div>
  );
}
