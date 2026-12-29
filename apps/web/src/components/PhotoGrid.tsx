import { RefObject, useEffect, useMemo, useRef, useState } from 'react';
import { useVirtualizer } from '@tanstack/react-virtual';
import {
  ArrowLeft,
  CheckSquare,
  CloudDownload,
  CloudUpload,
  ExternalLink,
  Film,
  FolderOpen,
  GitCompareArrows,
  HardDrive,
  Sparkles,
  Square,
  Tags,
  X,
} from 'lucide-react';
import {
  AlbumDetail,
  BatchMetadataPatch,
  PhotoRatingPatch,
  PhotoUnit,
} from '@eridani/shared';
import { resolveMediaUrl } from '../api/client';
import { formatBytes, getFileManagerLabel } from '../utils/format';
import { SyncBadge } from './AlbumGrid';
import { Lightbox } from './Lightbox';

interface PhotoGridProps {
  album: AlbumDetail;
  scrollContainerRef?: RefObject<HTMLDivElement | null>;
  initialPhotoId?: string;
  onInitialPhotoConsumed?: () => void;
  onBack: () => void;
  onOpenEditor: (albumId: string, filename?: string) => void;
  onRevealFileManager: (albumId: string, filename?: string) => void;
  onPushAlbum: (albumId: string) => void;
  onPullAlbum: (albumId: string) => void;
  onOffloadAlbum: (albumId: string) => void;
  onCompareAlbum?: (albumId: string, albumTitle?: string) => void;
  onRatePhoto: (albumId: string, photo: PhotoUnit, patch: PhotoRatingPatch) => void;
  onBatchUpdateMetadata?: (albumId: string, patch: BatchMetadataPatch) => Promise<void>;
  onRenderEditedPreviews?: (albumId: string) => void;
  onEditedPreviewCached?: (albumId: string, photoId: string) => void;
  busyAction: string | null;
}

type PhotoFilter = 'all' | 'edited' | 'exports' | 'picks' | 'raw' | 'video';

const GRID_GAP = 14;
const MIN_TILE_WIDTH = 220;
const ESTIMATED_ROW_HEIGHT = 235;

export function PhotoGrid({
  album,
  scrollContainerRef,
  initialPhotoId,
  onInitialPhotoConsumed,
  onBack,
  onOpenEditor,
  onRevealFileManager,
  onPushAlbum,
  onPullAlbum,
  onOffloadAlbum,
  onCompareAlbum,
  onRatePhoto,
  onBatchUpdateMetadata,
  onRenderEditedPreviews,
  onEditedPreviewCached,
  busyAction,
}: PhotoGridProps) {
  const [filter, setFilter] = useState<PhotoFilter>('all');
  const [lightboxIndex, setLightboxIndex] = useState<number | null>(null);
  const [selectMode, setSelectMode] = useState(false);
  const [selectedIds, setSelectedIds] = useState<Set<string>>(new Set());
  const [lastSelectedIdx, setLastSelectedIdx] = useState<number | null>(null);
  const [batchRating, setBatchRating] = useState<string>('');
  const [batchFlag, setBatchFlag] = useState<string>('');
  const [batchLabel, setBatchLabel] = useState<string>('');
  const [batchAddKeywords, setBatchAddKeywords] = useState('');
  const [batchRemoveKeywords, setBatchRemoveKeywords] = useState<Set<string>>(new Set());
  const [batchTitle, setBatchTitle] = useState('');
  const [batchCaption, setBatchCaption] = useState('');
  const [applyingBatch, setApplyingBatch] = useState(false);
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

  const exportPhotosCount = useMemo(
    () =>
      album.photos.filter(
        (p) => (p.exports?.length ?? 0) > 0 || p.isStandaloneExport,
      ).length,
    [album.photos],
  );

  const visiblePhotos = useMemo(() => {
    return album.photos.filter((p) => {
      if (filter === 'edited') return p.hasEdits;
      if (filter === 'exports') return (p.exports?.length ?? 0) > 0 || p.isStandaloneExport;
      if (filter === 'picks') return p.xmp?.pickFlag === 'pick' || (p.xmp?.rating ?? 0) >= 4;
      if (filter === 'raw') return Boolean(p.rawFile);
      if (filter === 'video') return Boolean(p.videoFile);
      return true;
    });
  }, [album.photos, filter]);

  useEffect(() => {
    if (!initialPhotoId) return;
    const found = visiblePhotos.findIndex((p) => p.id === initialPhotoId);
    if (found >= 0) {
      setLightboxIndex(found);
      onInitialPhotoConsumed?.();
    }
  }, [initialPhotoId, visiblePhotos, onInitialPhotoConsumed]);

  const commonKeywords = useMemo(() => {
    if (selectedIds.size === 0) return [];
    const counts = new Map<string, number>();
    for (const p of album.photos) {
      if (!selectedIds.has(p.id)) continue;
      for (const kw of p.xmp?.keywords ?? []) {
        counts.set(kw, (counts.get(kw) ?? 0) + 1);
      }
    }
    return Array.from(counts.keys()).sort();
  }, [album.photos, selectedIds]);

  const togglePhotoSelection = (photoId: string, idx: number, shiftKey: boolean) => {
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (shiftKey && lastSelectedIdx !== null) {
        const [lo, hi] = [Math.min(lastSelectedIdx, idx), Math.max(lastSelectedIdx, idx)];
        for (let i = lo; i <= hi; i += 1) {
          const item = visiblePhotos[i];
          if (item && item.location !== 'cloud') next.add(item.id);
        }
      } else if (next.has(photoId)) {
        next.delete(photoId);
      } else {
        next.add(photoId);
      }
      return next;
    });
    setLastSelectedIdx(idx);
  };

  const clearSelection = () => {
    setSelectedIds(new Set());
    setBatchRating('');
    setBatchFlag('');
    setBatchLabel('');
    setBatchAddKeywords('');
    setBatchRemoveKeywords(new Set());
    setBatchTitle('');
    setBatchCaption('');
    setLastSelectedIdx(null);
  };

  const handleApplyBatch = async () => {
    if (!onBatchUpdateMetadata || selectedIds.size === 0) return;
    const addKeywords = batchAddKeywords
      .split(',')
      .map((s) => s.trim())
      .filter(Boolean);
    const patch: BatchMetadataPatch = {
      photoIds: Array.from(selectedIds),
      ...(batchRating !== '' ? { rating: Number(batchRating) } : {}),
      ...(batchFlag !== '' ? { pickFlag: batchFlag as 'pick' | 'reject' | 'none' } : {}),
      ...(batchLabel !== '' ? { label: batchLabel === '__clear__' ? '' : batchLabel } : {}),
      ...(addKeywords.length > 0 ? { addKeywords } : {}),
      ...(batchRemoveKeywords.size > 0
        ? { removeKeywords: Array.from(batchRemoveKeywords) }
        : {}),
      ...(batchTitle.trim() !== '' ? { title: batchTitle.trim() } : {}),
      ...(batchCaption.trim() !== '' ? { caption: batchCaption.trim() } : {}),
    };
    setApplyingBatch(true);
    try {
      await onBatchUpdateMetadata(album.id, patch);
      setBatchRating('');
      setBatchFlag('');
      setBatchLabel('');
      setBatchAddKeywords('');
      setBatchRemoveKeywords(new Set());
      setBatchTitle('');
      setBatchCaption('');
    } finally {
      setApplyingBatch(false);
    }
  };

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
    const parts: string[] = [];
    if (p.rawFile) parts.push(p.rawFile.name.split('.').pop()?.toUpperCase() || 'RAW');
    if (p.jpegFile) parts.push('JPG');
    if (!p.rawFile && !p.jpegFile && p.otherImageFile) {
      parts.push(p.otherImageFile.name.split('.').pop()?.toUpperCase() || 'IMG');
    }
    if (p.videoFile) parts.push(p.videoFile.name.split('.').pop()?.toUpperCase() || 'VIDEO');
    return parts.join(' + ') || 'IMG';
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
              ...(exportPhotosCount > 0
                ? ([['exports', `Exports (${exportPhotosCount})`]] as [PhotoFilter, string][])
                : []),
              ['picks', 'Picks / 4★+'],
              ['raw', `RAW (${album.rawCount})`],
              ...((album.videoCount ?? 0) > 0
                ? ([['video', `Video (${album.videoCount})`]] as [PhotoFilter, string][])
                : []),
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

        <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
          {album.hasLocal && onBatchUpdateMetadata && (
            <button
              type="button"
              className={`btn btn-sm ${selectMode ? 'btn-primary' : ''}`}
              onClick={() => {
                setSelectMode((v) => {
                  if (v) clearSelection();
                  return !v;
                });
              }}
            >
              <CheckSquare size={13} />
              {selectMode ? 'Done Selecting' : 'Select'}
            </button>
          )}
          <div style={{ fontSize: 12, color: 'var(--text-muted)' }}>
            RAW + JPEG + Video + sidecars grouped per shot
          </div>
        </div>
      </div>

      {selectedIds.size > 0 && onBatchUpdateMetadata && (
        <div className="batch-bar">
          <div className="batch-bar-head">
            <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
              <Tags size={15} style={{ color: 'var(--accent)' }} />
              <strong>{selectedIds.size} selected</strong>
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                onClick={() =>
                  setSelectedIds(
                    new Set(visiblePhotos.filter((p) => p.location !== 'cloud').map((p) => p.id)),
                  )
                }
              >
                Select All Local
              </button>
              <button type="button" className="btn btn-ghost btn-sm" onClick={clearSelection}>
                <X size={12} /> Clear
              </button>
            </div>
            <button
              type="button"
              className="btn btn-primary btn-sm"
              disabled={applyingBatch}
              onClick={handleApplyBatch}
            >
              {applyingBatch ? 'Applying…' : `Apply to ${selectedIds.size} Photos`}
            </button>
          </div>

          <div className="batch-bar-controls">
            <select
              className="input batch-input"
              value={batchRating}
              onChange={(e) => setBatchRating(e.target.value)}
              aria-label="Batch rating"
            >
              <option value="">Rating (keep)</option>
              <option value="0">Clear (0★)</option>
              <option value="1">1★</option>
              <option value="2">2★</option>
              <option value="3">3★</option>
              <option value="4">4★</option>
              <option value="5">5★</option>
            </select>

            <select
              className="input batch-input"
              value={batchFlag}
              onChange={(e) => setBatchFlag(e.target.value)}
              aria-label="Batch flag"
            >
              <option value="">Flag (keep)</option>
              <option value="pick">Pick</option>
              <option value="reject">Reject</option>
              <option value="none">Unflagged</option>
            </select>

            <select
              className="input batch-input"
              value={batchLabel}
              onChange={(e) => setBatchLabel(e.target.value)}
              aria-label="Batch color label"
            >
              <option value="">Color (keep)</option>
              <option value="Red">Red</option>
              <option value="Yellow">Yellow</option>
              <option value="Green">Green</option>
              <option value="Blue">Blue</option>
              <option value="Purple">Purple</option>
              <option value="__clear__">Clear label</option>
            </select>

            <input
              className="input batch-input"
              style={{ minWidth: 180, flex: 1 }}
              placeholder="Add keywords (comma-separated)..."
              value={batchAddKeywords}
              onChange={(e) => setBatchAddKeywords(e.target.value)}
            />

            <input
              className="input batch-input"
              style={{ minWidth: 140 }}
              placeholder="Title (optional)..."
              value={batchTitle}
              onChange={(e) => setBatchTitle(e.target.value)}
            />

            <input
              className="input batch-input"
              style={{ minWidth: 160 }}
              placeholder="Caption (optional)..."
              value={batchCaption}
              onChange={(e) => setBatchCaption(e.target.value)}
            />
          </div>

          {commonKeywords.length > 0 && (
            <div className="batch-remove-row">
              <span style={{ fontSize: 11, color: 'var(--text-muted)' }}>Remove keywords:</span>
              {commonKeywords.map((kw) => {
                const marked = batchRemoveKeywords.has(kw);
                return (
                  <button
                    key={kw}
                    type="button"
                    className={`batch-kw-chip ${marked ? 'marked' : ''}`}
                    onClick={() =>
                      setBatchRemoveKeywords((prev) => {
                        const next = new Set(prev);
                        if (next.has(kw)) next.delete(kw);
                        else next.add(kw);
                        return next;
                      })
                    }
                  >
                    {kw} {marked ? '✕' : ''}
                  </button>
                );
              })}
            </div>
          )}
        </div>
      )}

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
                    const isSelected = selectedIds.has(photo.id);
                    return (
                      <div
                        key={photo.id}
                        className={`photo-tile ${photo.xmp?.pickFlag === 'reject' ? 'rejected' : ''} ${isSelected ? 'selected' : ''}`}
                      >
                        <div
                          className="photo-thumb-wrap"
                          onClick={(e) => {
                            if ((selectMode || e.metaKey || e.ctrlKey || e.shiftKey) && photo.location !== 'cloud') {
                              togglePhotoSelection(photo.id, idx, e.shiftKey);
                            } else {
                              setLightboxIndex(idx);
                            }
                          }}
                        >
                          {thumbSrc ? (
                            <img src={thumbSrc} alt={photo.displayName} loading="lazy" />
                          ) : (
                            <div className="album-cover-empty">
                              <HardDrive size={18} />
                              <span>Cloud Only</span>
                            </div>
                          )}

                          <div className="photo-overlay-top">
                            <span className="format-pill">
                              {photo.videoFile && <Film size={10} style={{ marginRight: 3 }} />}
                              {formatLabel(photo)}
                            </span>
                            {photo.proxyCached && photo.location === 'cloud' && (
                              <span className="proxy-pill">Proxy</span>
                            )}
                            {photo.hasEdits && <span className="edited-pill">Edited</span>}
                            {photo.isStandaloneExport ? (
                              <span className="export-pill">Export</span>
                            ) : (photo.exports?.length ?? 0) > 0 ? (
                              <span className="export-pill">
                                {photo.exports.length} exp
                              </span>
                            ) : null}
                          </div>

                          {(selectMode || isSelected) && photo.location !== 'cloud' && (
                            <button
                              type="button"
                              className={`photo-select-check ${isSelected ? 'checked' : ''}`}
                              aria-label={`Select ${photo.displayName}`}
                              onClick={(e) => {
                                e.stopPropagation();
                                togglePhotoSelection(photo.id, idx, e.shiftKey);
                              }}
                            >
                              {isSelected ? <CheckSquare size={15} /> : <Square size={15} />}
                            </button>
                          )}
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
          onRevealFileManager={(p, filename) =>
            onRevealFileManager(
              album.id,
              filename ?? p.rawFile?.name ?? p.jpegFile?.name ?? p.otherImageFile?.name,
            )
          }
          onRatePhoto={(p, patch) => onRatePhoto(album.id, p, patch)}
          onBatchUpdateMetadata={
            onBatchUpdateMetadata
              ? (patch) => onBatchUpdateMetadata(album.id, patch)
              : undefined
          }
          onEditedPreviewCached={(photoId) => onEditedPreviewCached?.(album.id, photoId)}
        />
      )}
    </div>
  );
}
