import { RefObject, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useVirtualizer } from '@tanstack/react-virtual';
import {
  ArrowDownWideNarrow,
  ArrowLeft,
  ArrowUpNarrowWide,
  BookmarkPlus,
  CheckSquare,
  CloudDownload,
  CloudUpload,
  Columns2,
  Download,
  ExternalLink,
  Film,
  FolderInput,
  FolderOpen,
  GitCompareArrows,
  HardDrive,
  Pencil,
  Sparkles,
  Square,
  Tags,
  Trash2,
  X,
} from 'lucide-react';
import {
  AlbumDetail,
  AlbumSummary,
  BatchMetadataPatch,
  CollectionSummary,
  DeletePhotosResult,
  ExportPhotoItem,
  PhotoRatingPatch,
  PhotoUnit,
} from '@eridani/shared';
import { resolveMediaUrl } from '../api/client';
import { COLOR_LABEL_KEY_MAP, COLOR_LABELS } from '../utils/culling';
import { formatBytes, getFileManagerLabel } from '../utils/format';
import { SyncBadge } from './AlbumGrid';
import { Lightbox } from './Lightbox';
import { QuickExportModal } from './QuickExportModal';

interface PhotoGridProps {
  album: AlbumDetail;
  allAlbums?: AlbumSummary[];
  collections?: CollectionSummary[];
  localRoot?: string;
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
  onDeletePhotos?: (
    albumId: string,
    photoIds: string[],
    permanent?: boolean,
  ) => Promise<DeletePhotosResult | void>;
  onRenameAlbum?: (albumId: string, newFolderName: string) => Promise<void>;
  onMovePhotos?: (albumId: string, photoIds: string[], targetAlbumId: string) => Promise<void>;
  onSetAlbumCover?: (albumId: string, photoId: string | null) => Promise<void>;
  onAddToCollection?: (collectionId: string, items: ExportPhotoItem[]) => Promise<void>;
  onCreateCollectionAndAdd?: (name: string, items: ExportPhotoItem[]) => Promise<void>;
  onNotify?: (msg: string, kind?: 'success' | 'error') => void;
  onExportCompleted?: () => void;
  onRenderEditedPreviews?: (albumId: string) => void;
  onEditedPreviewCached?: (albumId: string, photoId: string) => void;
  busyAction: string | null;
}

type PhotoFilter = 'all' | 'edited' | 'exports' | 'picks' | 'raw' | 'video';
type SortBy = 'capturedAt' | 'name' | 'rating' | 'size';
type SortDir = 'asc' | 'desc';
type FlagFilter = 'all' | 'pick' | 'unflagged' | 'hide_rejected' | 'reject';
type RatingFilter = 'any' | 'unrated' | '1' | '2' | '3' | '4' | '5';

const GRID_GAP = 14;

function readStorage<T extends string>(key: string, fallback: T): T {
  try {
    const v = window.localStorage.getItem(key);
    return (v as T) || fallback;
  } catch {
    return fallback;
  }
}

function readTileWidth(): number {
  try {
    const raw = Number(window.localStorage.getItem('eridani.grid.tileWidth'));
    if (Number.isFinite(raw) && raw >= 140 && raw <= 380) return Math.round(raw);
  } catch {
    // ignore storage errors
  }
  return 220;
}

export function PhotoGrid({
  album,
  allAlbums,
  collections,
  localRoot,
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
  onDeletePhotos,
  onRenameAlbum,
  onMovePhotos,
  onSetAlbumCover,
  onAddToCollection,
  onCreateCollectionAndAdd,
  onNotify,
  onExportCompleted,
  onRenderEditedPreviews,
  onEditedPreviewCached,
  busyAction,
}: PhotoGridProps) {
  const [filter, setFilter] = useState<PhotoFilter>('all');
  const [flagFilter, setFlagFilter] = useState<FlagFilter>('all');
  const [ratingFilter, setRatingFilter] = useState<RatingFilter>('any');
  const [labelFilter, setLabelFilter] = useState<string>('any');
  const [sortBy, setSortBy] = useState<SortBy>(() => {
    const v = readStorage('eridani.grid.sortBy', 'capturedAt');
    return v === 'capturedAt' || v === 'name' || v === 'rating' || v === 'size' ? v : 'capturedAt';
  });
  const [sortDir, setSortDir] = useState<SortDir>(() => {
    const v = readStorage('eridani.grid.sortDir', 'asc');
    return v === 'asc' || v === 'desc' ? v : 'asc';
  });
  const [tileWidth, setTileWidth] = useState<number>(() => readTileWidth());
  const [lightboxIndex, setLightboxIndex] = useState<number | null>(null);
  const [lightboxCompareIndex, setLightboxCompareIndex] = useState<number | null>(null);
  const [focusedIndex, setFocusedIndex] = useState<number | null>(null);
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
  const [pendingTrash, setPendingTrash] = useState<{ label: string; photos: PhotoUnit[] } | null>(
    null,
  );
  const [trashing, setTrashing] = useState(false);
  const [renaming, setRenaming] = useState(false);
  const [renameDraft, setRenameDraft] = useState('');
  const [savingRename, setSavingRename] = useState(false);
  const [showMoveBar, setShowMoveBar] = useState(false);
  const [moveTargetExisting, setMoveTargetExisting] = useState('');
  const [moveTargetNew, setMoveTargetNew] = useState('');
  const [movingPhotos, setMovingPhotos] = useState(false);
  const [showCollectionBar, setShowCollectionBar] = useState(false);
  const [colTargetExisting, setColTargetExisting] = useState('');
  const [colTargetNew, setColTargetNew] = useState('');
  const [addingToCol, setAddingToCol] = useState(false);
  const [exportItems, setExportItems] = useState<ExportPhotoItem[] | null>(null);
  const cullUndoStackRef = useRef<Array<{ photo: PhotoUnit; prev: PhotoRatingPatch }>>([]);
  const gridContainerRef = useRef<HTMLDivElement>(null);
  const prefetchedPreviewsRef = useRef<Set<string>>(new Set());
  const hoverPrefetchTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const [containerWidth, setContainerWidth] = useState(960);
  const editorName = album.editorCli?.editorName || 'Editor';

  useEffect(() => {
    try {
      window.localStorage.setItem('eridani.grid.sortBy', sortBy);
      window.localStorage.setItem('eridani.grid.sortDir', sortDir);
    } catch {
      // ignore storage errors
    }
  }, [sortBy, sortDir]);

  useEffect(() => {
    try {
      window.localStorage.setItem('eridani.grid.tileWidth', String(tileWidth));
    } catch {
      // ignore storage errors
    }
  }, [tileWidth]);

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

  const rejectedLocalPhotos = useMemo(
    () => album.photos.filter((p) => p.xmp?.pickFlag === 'reject' && p.location !== 'cloud'),
    [album.photos],
  );

  const hasSecondaryFilters =
    flagFilter !== 'all' || ratingFilter !== 'any' || labelFilter !== 'any';

  const visiblePhotos = useMemo(() => {
    const filtered = album.photos.filter((p) => {
      if (filter === 'edited' && !p.hasEdits) return false;
      if (filter === 'exports' && !((p.exports?.length ?? 0) > 0 || p.isStandaloneExport)) {
        return false;
      }
      if (filter === 'picks' && !(p.xmp?.pickFlag === 'pick' || (p.xmp?.rating ?? 0) >= 4)) {
        return false;
      }
      if (filter === 'raw' && !p.rawFile) return false;
      if (filter === 'video' && !p.videoFile) return false;

      const flag = p.xmp?.pickFlag ?? 'none';
      if (flagFilter === 'pick' && flag !== 'pick') return false;
      if (flagFilter === 'unflagged' && flag !== 'none') return false;
      if (flagFilter === 'hide_rejected' && flag === 'reject') return false;
      if (flagFilter === 'reject' && flag !== 'reject') return false;

      const rating = p.xmp?.rating ?? 0;
      if (ratingFilter === 'unrated' && rating > 0) return false;
      if (ratingFilter !== 'any' && ratingFilter !== 'unrated') {
        if (rating < Number(ratingFilter)) return false;
      }

      if (labelFilter !== 'any') {
        const lbl = (p.xmp?.label ?? '').toLowerCase();
        if (lbl !== labelFilter.toLowerCase()) return false;
      }
      return true;
    });

    const dir = sortDir === 'asc' ? 1 : -1;
    return filtered.slice().sort((a, b) => {
      let cmp = 0;
      if (sortBy === 'capturedAt') {
        const ta = a.capturedAt ?? '';
        const tb = b.capturedAt ?? '';
        if (ta && tb) {
          cmp = ta.localeCompare(tb);
        } else if (ta && !tb) {
          return -1;
        } else if (!ta && tb) {
          return 1;
        }
        if (cmp === 0) cmp = a.displayName.localeCompare(b.displayName, undefined, { numeric: true });
      } else if (sortBy === 'name') {
        cmp = a.displayName.localeCompare(b.displayName, undefined, { numeric: true });
      } else if (sortBy === 'rating') {
        cmp = (a.xmp?.rating ?? 0) - (b.xmp?.rating ?? 0);
        if (cmp === 0) {
          cmp = (a.capturedAt ?? '').localeCompare(b.capturedAt ?? '');
        }
        if (cmp === 0) cmp = a.displayName.localeCompare(b.displayName, undefined, { numeric: true });
      } else if (sortBy === 'size') {
        cmp = a.totalBytes - b.totalBytes;
        if (cmp === 0) cmp = a.displayName.localeCompare(b.displayName, undefined, { numeric: true });
      }
      return cmp * dir;
    });
  }, [album.photos, filter, flagFilter, ratingFilter, labelFilter, sortBy, sortDir]);

  useEffect(() => {
    if (!initialPhotoId) return;
    const found = visiblePhotos.findIndex((p) => p.id === initialPhotoId);
    if (found >= 0) {
      setLightboxIndex(found);
      onInitialPhotoConsumed?.();
    }
  }, [initialPhotoId, visiblePhotos, onInitialPhotoConsumed]);

  useEffect(() => {
    if (lightboxIndex === null) return;
    if (visiblePhotos.length === 0) {
      setLightboxIndex(null);
    } else if (lightboxIndex >= visiblePhotos.length) {
      setLightboxIndex(visiblePhotos.length - 1);
    }
  }, [lightboxIndex, visiblePhotos.length]);

  useEffect(() => {
    if (focusedIndex === null) return;
    if (visiblePhotos.length === 0) {
      setFocusedIndex(null);
    } else if (focusedIndex >= visiblePhotos.length) {
      setFocusedIndex(visiblePhotos.length - 1);
    }
  }, [focusedIndex, visiblePhotos.length]);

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
    setFocusedIndex(idx);
  };

  const clearSelection = useCallback(() => {
    setSelectedIds(new Set());
    setBatchRating('');
    setBatchFlag('');
    setBatchLabel('');
    setBatchAddKeywords('');
    setBatchRemoveKeywords(new Set());
    setBatchTitle('');
    setBatchCaption('');
    setShowMoveBar(false);
    setMoveTargetExisting('');
    setMoveTargetNew('');
    setShowCollectionBar(false);
    setColTargetExisting('');
    setColTargetNew('');
    setLastSelectedIdx(null);
  }, []);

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

  const handleConfirmTrash = async () => {
    if (!pendingTrash || !onDeletePhotos || pendingTrash.photos.length === 0) return;
    setTrashing(true);
    try {
      const ids = pendingTrash.photos.map((p) => p.id);
      await onDeletePhotos(album.id, ids, false);
      setPendingTrash(null);
      setSelectedIds((prev) => {
        const next = new Set(prev);
        for (const id of ids) next.delete(id);
        return next;
      });
    } finally {
      setTrashing(false);
    }
  };

  const handleSaveRename = async () => {
    const trimmed = renameDraft.trim();
    if (!onRenameAlbum || !trimmed || trimmed === album.folderName) {
      setRenaming(false);
      return;
    }
    setSavingRename(true);
    try {
      await onRenameAlbum(album.id, trimmed);
      setRenaming(false);
    } finally {
      setSavingRename(false);
    }
  };

  const handleMoveSelected = async () => {
    if (!onMovePhotos || selectedIds.size === 0) return;
    const target = moveTargetNew.trim() || moveTargetExisting;
    if (!target) return;
    const localIds = album.photos
      .filter((p) => selectedIds.has(p.id) && p.location !== 'cloud')
      .map((p) => p.id);
    if (localIds.length === 0) return;
    setMovingPhotos(true);
    try {
      await onMovePhotos(album.id, localIds, target);
      clearSelection();
    } finally {
      setMovingPhotos(false);
    }
  };

  const handleAddSelectedToCollection = async () => {
    if (selectedIds.size === 0) return;
    const items: ExportPhotoItem[] = album.photos
      .filter((p) => selectedIds.has(p.id))
      .map((p) => ({ albumId: album.id, photoId: p.id }));
    if (items.length === 0) return;
    setAddingToCol(true);
    try {
      if (colTargetNew.trim() && onCreateCollectionAndAdd) {
        await onCreateCollectionAndAdd(colTargetNew.trim(), items);
      } else if (colTargetExisting && onAddToCollection) {
        await onAddToCollection(colTargetExisting, items);
      } else {
        return;
      }
      setShowCollectionBar(false);
      setColTargetExisting('');
      setColTargetNew('');
    } finally {
      setAddingToCol(false);
    }
  };

  const colCount = Math.max(
    1,
    Math.floor((containerWidth + GRID_GAP) / (tileWidth + GRID_GAP)),
  );
  const rowCount = Math.ceil(visiblePhotos.length / colCount);
  const estimatedRowHeight = Math.round(tileWidth * 0.78) + 64;

  const rowVirtualizer = useVirtualizer({
    count: rowCount,
    getScrollElement: () => scrollContainerRef?.current ?? null,
    estimateSize: () => estimatedRowHeight,
    overscan: 4,
  });

  useEffect(() => {
    rowVirtualizer.measure();
  }, [tileWidth, colCount, rowVirtualizer]);

  const openCompareFromGrid = useCallback(() => {
    if (visiblePhotos.length < 2) return;
    if (selectedIds.size >= 2) {
      const picked: number[] = [];
      for (let i = 0; i < visiblePhotos.length; i += 1) {
        if (selectedIds.has(visiblePhotos[i].id)) {
          picked.push(i);
          if (picked.length === 2) break;
        }
      }
      if (picked.length === 2) {
        setLightboxIndex(picked[0]);
        setLightboxCompareIndex(picked[1]);
        return;
      }
    }
    const base = focusedIndex !== null && visiblePhotos[focusedIndex] ? focusedIndex : 0;
    const second = base + 1 < visiblePhotos.length ? base + 1 : base - 1;
    setLightboxIndex(base);
    setLightboxCompareIndex(second);
  }, [focusedIndex, selectedIds, visiblePhotos]);

  useEffect(() => {
    if (lightboxIndex !== null) return;
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      const isTyping =
        target &&
        (target.tagName === 'INPUT' ||
          target.tagName === 'TEXTAREA' ||
          target.tagName === 'SELECT' ||
          target.isContentEditable);
      if (isTyping || visiblePhotos.length === 0) return;

      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'z') {
        const last = cullUndoStackRef.current.pop();
        if (last) {
          e.preventDefault();
          onRatePhoto(album.id, last.photo, last.prev);
        }
        return;
      }

      if (
        e.key === 'ArrowRight' ||
        e.key === 'ArrowLeft' ||
        e.key === 'ArrowDown' ||
        e.key === 'ArrowUp'
      ) {
        e.preventDefault();
        setFocusedIndex((curr) => {
          const base = curr === null ? 0 : curr;
          let next = base;
          if (e.key === 'ArrowRight') next = Math.min(visiblePhotos.length - 1, base + 1);
          else if (e.key === 'ArrowLeft') next = Math.max(0, base - 1);
          else if (e.key === 'ArrowDown') {
            next = Math.min(visiblePhotos.length - 1, base + colCount);
          } else if (e.key === 'ArrowUp') {
            next = Math.max(0, base - colCount);
          }
          rowVirtualizer.scrollToIndex(Math.floor(next / colCount), { align: 'auto' });
          return next;
        });
        return;
      }

      if ((e.key === 'Enter' || e.key === ' ') && focusedIndex !== null && visiblePhotos[focusedIndex]) {
        e.preventDefault();
        setLightboxIndex(focusedIndex);
        return;
      }

      if ((e.key === 'Delete' || e.key === 'Backspace') && onDeletePhotos) {
        const selectedLocal =
          selectedIds.size > 0
            ? album.photos.filter((p) => selectedIds.has(p.id) && p.location !== 'cloud')
            : focusedIndex !== null &&
                visiblePhotos[focusedIndex] &&
                visiblePhotos[focusedIndex].location !== 'cloud'
              ? [visiblePhotos[focusedIndex]]
              : [];
        if (selectedLocal.length > 0) {
          e.preventDefault();
          setPendingTrash({
            label:
              selectedLocal.length === 1
                ? selectedLocal[0].displayName
                : `${selectedLocal.length} selected shots`,
            photos: selectedLocal,
          });
        }
        return;
      }

      const keyLower = e.key.toLowerCase();
      let patch: PhotoRatingPatch | null = null;
      if (e.key >= '1' && e.key <= '5') {
        patch = { rating: Number(e.key) };
      } else if (e.key === '0') {
        patch = { rating: 0 };
      } else if (e.key in COLOR_LABEL_KEY_MAP) {
        const color = COLOR_LABEL_KEY_MAP[e.key];
        const refPhoto = focusedIndex !== null ? visiblePhotos[focusedIndex] : undefined;
        const currLabel = refPhoto?.xmp?.label ?? '';
        patch = { label: currLabel.toLowerCase() === color.toLowerCase() ? '' : color };
      } else if (keyLower === 'p') {
        const refPhoto = focusedIndex !== null ? visiblePhotos[focusedIndex] : undefined;
        patch = { pickFlag: refPhoto?.xmp?.pickFlag === 'pick' ? 'none' : 'pick' };
      } else if (keyLower === 'x') {
        const refPhoto = focusedIndex !== null ? visiblePhotos[focusedIndex] : undefined;
        patch = { pickFlag: refPhoto?.xmp?.pickFlag === 'reject' ? 'none' : 'reject' };
      } else if (keyLower === 'c' && visiblePhotos.length >= 2) {
        e.preventDefault();
        openCompareFromGrid();
        return;
      }

      if (!patch) return;

      if (selectedIds.size > 0 && onBatchUpdateMetadata) {
        e.preventDefault();
        const localIds = album.photos
          .filter((p) => selectedIds.has(p.id) && p.location !== 'cloud')
          .map((p) => p.id);
        if (localIds.length > 0) {
          void onBatchUpdateMetadata(album.id, {
            photoIds: localIds,
            ...(patch.rating !== undefined ? { rating: patch.rating ?? 0 } : {}),
            ...(patch.pickFlag !== undefined ? { pickFlag: patch.pickFlag } : {}),
            ...(patch.label !== undefined ? { label: patch.label } : {}),
          });
        }
      } else if (focusedIndex !== null) {
        const targetPhoto = visiblePhotos[focusedIndex];
        if (targetPhoto && targetPhoto.location !== 'cloud') {
          e.preventDefault();
          const prev: PhotoRatingPatch = {
            ...(patch.rating !== undefined ? { rating: targetPhoto.xmp?.rating ?? 0 } : {}),
            ...(patch.pickFlag !== undefined
              ? { pickFlag: targetPhoto.xmp?.pickFlag ?? 'none' }
              : {}),
            ...(patch.label !== undefined ? { label: targetPhoto.xmp?.label ?? '' } : {}),
          };
          cullUndoStackRef.current.push({ photo: targetPhoto, prev });
          if (cullUndoStackRef.current.length > 50) cullUndoStackRef.current.shift();
          onRatePhoto(album.id, targetPhoto, patch);
        }
      }
    };

    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [
    album.id,
    album.photos,
    colCount,
    focusedIndex,
    lightboxIndex,
    onBatchUpdateMetadata,
    onDeletePhotos,
    onRatePhoto,
    openCompareFromGrid,
    rowVirtualizer,
    selectedIds,
    visiblePhotos,
  ]);

  const warmPhotoPreview = useCallback((photo: PhotoUnit | undefined) => {
    if (!photo || photo.location === 'cloud' || !photo.thumbnailUrl) return;
    const sep = photo.thumbnailUrl.includes('?') ? '&' : '?';
    const url = resolveMediaUrl(`${photo.thumbnailUrl}${sep}variant=preview&priority=low`);
    if (!url || prefetchedPreviewsRef.current.has(url)) return;
    if (prefetchedPreviewsRef.current.size >= 300) {
      prefetchedPreviewsRef.current.clear();
    }
    prefetchedPreviewsRef.current.add(url);
    fetch(url).catch(() => {});
  }, []);

  useEffect(() => {
    if (focusedIndex === null || lightboxIndex !== null) return;
    const target = visiblePhotos[focusedIndex];
    if (!target) return;
    const t = window.setTimeout(() => warmPhotoPreview(target), 150);
    return () => window.clearTimeout(t);
  }, [focusedIndex, lightboxIndex, visiblePhotos, warmPhotoPreview]);

  useEffect(() => {
    return () => {
      if (hoverPrefetchTimerRef.current) {
        clearTimeout(hoverPrefetchTimerRef.current);
      }
    };
  }, []);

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
              {renaming ? (
                <form
                  style={{ display: 'flex', alignItems: 'center', gap: 6 }}
                  onSubmit={(e) => {
                    e.preventDefault();
                    void handleSaveRename();
                  }}
                >
                  <input
                    id="input-rename-album"
                    className="input"
                    style={{ fontSize: 15, padding: '4px 8px', width: 260 }}
                    value={renameDraft}
                    autoFocus
                    disabled={savingRename}
                    onChange={(e) => setRenameDraft(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === 'Escape') {
                        e.preventDefault();
                        setRenaming(false);
                      }
                    }}
                  />
                  <button
                    type="submit"
                    className="btn btn-primary btn-sm"
                    disabled={savingRename || !renameDraft.trim()}
                  >
                    {savingRename ? 'Saving…' : 'Save'}
                  </button>
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm"
                    disabled={savingRename}
                    onClick={() => setRenaming(false)}
                  >
                    Cancel
                  </button>
                </form>
              ) : (
                <>
                  <h2 style={{ margin: 0, fontSize: 18, letterSpacing: '-0.02em' }}>{album.title}</h2>
                  {album.hasLocal && onRenameAlbum && (
                    <button
                      id="btn-rename-album"
                      type="button"
                      className="btn btn-ghost btn-sm"
                      title="Rename local album folder"
                      aria-label="Rename album"
                      onClick={() => {
                        setRenameDraft(album.folderName);
                        setRenaming(true);
                      }}
                    >
                      <Pencil size={13} />
                    </button>
                  )}
                </>
              )}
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

        <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
          {rejectedLocalPhotos.length > 0 && onDeletePhotos && (
            <button
              id="btn-purge-rejected"
              type="button"
              className="btn btn-danger btn-sm"
              disabled={trashing}
              onClick={() =>
                setPendingTrash({
                  label: `${rejectedLocalPhotos.length} rejected shot${rejectedLocalPhotos.length === 1 ? '' : 's'}`,
                  photos: rejectedLocalPhotos,
                })
              }
            >
              <Trash2 size={13} />
              Purge Rejected ({rejectedLocalPhotos.length})
            </button>
          )}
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
          <label className="grid-density-control" title="Thumbnail size">
            <span>Size</span>
            <input
              type="range"
              min={140}
              max={380}
              step={10}
              value={tileWidth}
              aria-label="Grid thumbnail size"
              onChange={(e) => setTileWidth(Number(e.target.value))}
            />
          </label>
        </div>
      </div>

      <div className="cull-secondary-filters">
        <select
          className="input batch-input"
          value={flagFilter}
          onChange={(e) => setFlagFilter(e.target.value as FlagFilter)}
          aria-label="Filter by flag"
        >
          <option value="all">All Flags</option>
          <option value="pick">Picks only</option>
          <option value="unflagged">Unflagged</option>
          <option value="hide_rejected">Hide rejected</option>
          <option value="reject">Rejected only</option>
        </select>

        <select
          className="input batch-input"
          value={ratingFilter}
          onChange={(e) => setRatingFilter(e.target.value as RatingFilter)}
          aria-label="Filter by rating"
        >
          <option value="any">Any Rating</option>
          <option value="unrated">Unrated (0★)</option>
          <option value="1">1★+</option>
          <option value="2">2★+</option>
          <option value="3">3★+</option>
          <option value="4">4★+</option>
          <option value="5">5★ only</option>
        </select>

        <select
          className="input batch-input"
          value={labelFilter}
          onChange={(e) => setLabelFilter(e.target.value)}
          aria-label="Filter by color label"
        >
          <option value="any">Any Color</option>
          {COLOR_LABELS.map((c) => (
            <option key={c} value={c}>
              {c}
            </option>
          ))}
        </select>

        {hasSecondaryFilters && (
          <button
            type="button"
            className="btn btn-ghost btn-sm"
            onClick={() => {
              setFlagFilter('all');
              setRatingFilter('any');
              setLabelFilter('any');
            }}
          >
            <X size={12} /> Clear Filters
          </button>
        )}

        <div style={{ marginLeft: 'auto', display: 'flex', alignItems: 'center', gap: 6 }}>
          <span style={{ fontSize: 11.5, color: 'var(--text-muted)' }}>Sort</span>
          <select
            className="input batch-input"
            value={sortBy}
            onChange={(e) => setSortBy(e.target.value as SortBy)}
            aria-label="Sort photos"
          >
            <option value="capturedAt">Capture Time</option>
            <option value="name">Filename</option>
            <option value="rating">Rating</option>
            <option value="size">File Size</option>
          </select>
          <button
            type="button"
            className="btn btn-sm"
            title={`Sort ${sortDir === 'asc' ? 'descending' : 'ascending'}`}
            aria-label={`Sort ${sortDir === 'asc' ? 'descending' : 'ascending'}`}
            onClick={() => setSortDir((d) => (d === 'asc' ? 'desc' : 'asc'))}
          >
            {sortDir === 'asc' ? <ArrowUpNarrowWide size={13} /> : <ArrowDownWideNarrow size={13} />}
          </button>
        </div>
      </div>

      {pendingTrash && (
        <div className="trash-confirm-bar" role="alertdialog" aria-label="Confirm move to trash">
          <div>
            Move <strong>{pendingTrash.label}</strong> (
            <span className="mono">
              {formatBytes(pendingTrash.photos.reduce((sum, p) => sum + p.totalBytes, 0))}
            </span>
            ) to <span className="mono">.eridani/trash/</span>? All grouped files (RAW + JPEG +
            sidecars + local exports) move together safely.
          </div>
          <div style={{ display: 'flex', gap: 8 }}>
            <button
              type="button"
              className="btn btn-sm"
              disabled={trashing}
              onClick={() => setPendingTrash(null)}
            >
              Cancel
            </button>
            <button
              id="btn-confirm-trash"
              type="button"
              className="btn btn-danger btn-sm"
              disabled={trashing}
              onClick={handleConfirmTrash}
            >
              <Trash2 size={13} />
              {trashing ? 'Moving…' : 'Confirm Move to Trash'}
            </button>
          </div>
        </div>
      )}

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
            <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
              {selectedIds.size >= 2 && (
                <button
                  type="button"
                  className="btn btn-sm"
                  onClick={openCompareFromGrid}
                  title="Compare first 2 selected shots side-by-side (key C)"
                >
                  <Columns2 size={13} />
                  Compare (2)
                </button>
              )}
              <button
                type="button"
                className="btn btn-sm"
                onClick={() => {
                  const localItems: ExportPhotoItem[] = album.photos
                    .filter((p) => selectedIds.has(p.id) && p.location !== 'cloud')
                    .map((p) => ({ albumId: album.id, photoId: p.id }));
                  if (localItems.length > 0) {
                    setExportItems(localItems);
                  } else {
                    onNotify?.('No local photos selected for export (pull cloud-only shots first).', 'error');
                  }
                }}
                title="Export selected shots as resized JPEGs"
              >
                <Download size={13} />
                Export…
              </button>
              {(onAddToCollection || onCreateCollectionAndAdd) && (
                <button
                  type="button"
                  className="btn btn-sm"
                  disabled={addingToCol || applyingBatch || trashing}
                  onClick={() => {
                    setShowCollectionBar((v) => !v);
                    setShowMoveBar(false);
                  }}
                >
                  <BookmarkPlus size={13} />
                  + Collection…
                </button>
              )}
              {onMovePhotos && (
                <button
                  type="button"
                  className="btn btn-sm"
                  disabled={movingPhotos || applyingBatch || trashing}
                  onClick={() => {
                    setShowMoveBar((v) => !v);
                    setShowCollectionBar(false);
                  }}
                >
                  <FolderInput size={13} />
                  Move to…
                </button>
              )}
              {onDeletePhotos && (
                <button
                  type="button"
                  className="btn btn-danger btn-sm"
                  disabled={trashing || applyingBatch}
                  onClick={() => {
                    const localPhotos = album.photos.filter(
                      (p) => selectedIds.has(p.id) && p.location !== 'cloud',
                    );
                    if (localPhotos.length > 0) {
                      setPendingTrash({
                        label: `${localPhotos.length} selected shot${localPhotos.length === 1 ? '' : 's'}`,
                        photos: localPhotos,
                      });
                    }
                  }}
                >
                  <Trash2 size={13} />
                  Move to Trash
                </button>
              )}
              <button
                type="button"
                className="btn btn-primary btn-sm"
                disabled={applyingBatch}
                onClick={handleApplyBatch}
              >
                {applyingBatch ? 'Applying…' : `Apply to ${selectedIds.size} Photos`}
              </button>
            </div>
          </div>

          {showCollectionBar && (onAddToCollection || onCreateCollectionAndAdd) && (
            <div
              style={{
                display: 'flex',
                alignItems: 'center',
                gap: 8,
                flexWrap: 'wrap',
                padding: '8px 10px',
                borderRadius: 6,
                background: 'var(--bg-elevated)',
                border: '1px solid var(--border)',
              }}
            >
              <select
                className="input batch-input"
                value={colTargetExisting}
                disabled={addingToCol}
                onChange={(e) => setColTargetExisting(e.target.value)}
                aria-label="Target existing collection"
              >
                <option value="">Select existing collection…</option>
                {(collections ?? []).map((c) => (
                  <option key={c.id} value={c.id}>
                    {c.name} ({c.itemCount})
                  </option>
                ))}
              </select>
              {onCreateCollectionAndAdd && (
                <input
                  className="input batch-input"
                  style={{ minWidth: 200 }}
                  placeholder="Or new collection name"
                  value={colTargetNew}
                  disabled={addingToCol}
                  onChange={(e) => setColTargetNew(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter') {
                      e.preventDefault();
                      void handleAddSelectedToCollection();
                    } else if (e.key === 'Escape') {
                      e.preventDefault();
                      setShowCollectionBar(false);
                    }
                  }}
                />
              )}
              <button
                type="button"
                className="btn btn-primary btn-sm"
                disabled={addingToCol || !(colTargetNew.trim() || colTargetExisting)}
                onClick={() => void handleAddSelectedToCollection()}
              >
                {addingToCol ? 'Adding…' : 'Add'}
              </button>
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                disabled={addingToCol}
                onClick={() => setShowCollectionBar(false)}
              >
                Cancel
              </button>
            </div>
          )}

          {showMoveBar && onMovePhotos && (
            <div
              style={{
                display: 'flex',
                alignItems: 'center',
                gap: 8,
                flexWrap: 'wrap',
                padding: '8px 10px',
                borderRadius: 6,
                background: 'var(--bg-elevated)',
                border: '1px solid var(--border)',
              }}
            >
              <select
                className="input batch-input"
                value={moveTargetExisting}
                disabled={movingPhotos}
                onChange={(e) => setMoveTargetExisting(e.target.value)}
                aria-label="Target existing album"
              >
                <option value="">Select existing album…</option>
                {(allAlbums ?? [])
                  .filter((a) => a.id !== album.id && a.hasLocal)
                  .map((a) => (
                    <option key={a.id} value={a.id}>
                      {a.title} ({a.id})
                    </option>
                  ))}
              </select>
              <input
                className="input batch-input"
                style={{ minWidth: 220 }}
                placeholder="Or new album path (e.g. 2026/20260714 Trip)"
                value={moveTargetNew}
                disabled={movingPhotos}
                onChange={(e) => setMoveTargetNew(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter') {
                    e.preventDefault();
                    void handleMoveSelected();
                  } else if (e.key === 'Escape') {
                    e.preventDefault();
                    setShowMoveBar(false);
                  }
                }}
              />
              <button
                type="button"
                className="btn btn-primary btn-sm"
                disabled={movingPhotos || !(moveTargetNew.trim() || moveTargetExisting)}
                onClick={() => void handleMoveSelected()}
              >
                {movingPhotos ? 'Moving…' : 'Move'}
              </button>
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                disabled={movingPhotos}
                onClick={() => setShowMoveBar(false)}
              >
                Cancel
              </button>
            </div>
          )}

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
                    const isFocused = focusedIndex === idx;
                    const colorLabelLower = photo.xmp?.label?.toLowerCase();
                    return (
                      <div
                        key={photo.id}
                        className={`photo-tile ${photo.xmp?.pickFlag === 'reject' ? 'rejected' : ''} ${isSelected ? 'selected' : ''} ${isFocused ? 'focused' : ''}`}
                      >
                        <div
                          className="photo-thumb-wrap"
                          onMouseEnter={() => {
                            if (hoverPrefetchTimerRef.current) {
                              clearTimeout(hoverPrefetchTimerRef.current);
                            }
                            hoverPrefetchTimerRef.current = setTimeout(
                              () => warmPhotoPreview(photo),
                              120,
                            );
                          }}
                          onMouseLeave={() => {
                            if (hoverPrefetchTimerRef.current) {
                              clearTimeout(hoverPrefetchTimerRef.current);
                              hoverPrefetchTimerRef.current = null;
                            }
                          }}
                          onClick={(e) => {
                            setFocusedIndex(idx);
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
                              {colorLabelLower &&
                                ['red', 'yellow', 'green', 'blue', 'purple'].includes(
                                  colorLabelLower,
                                ) && (
                                  <span
                                    className={`color-label-dot ${colorLabelLower}`}
                                    title={`Label: ${photo.xmp?.label}`}
                                  />
                                )}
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
          initialCompareIndex={lightboxCompareIndex ?? undefined}
          editorCli={album.editorCli}
          onChangeIndex={setLightboxIndex}
          onClose={() => {
            setLightboxIndex(null);
            setLightboxCompareIndex(null);
          }}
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
          onDeletePhoto={
            onDeletePhotos
              ? async (p) => {
                  await onDeletePhotos(album.id, [p.id], false);
                }
              : undefined
          }
          coverPhotoId={album.coverPhotoId}
          collections={collections}
          onSetAlbumCover={
            onSetAlbumCover
              ? (p) => onSetAlbumCover(album.id, album.coverPhotoId === p.id ? null : p.id)
              : undefined
          }
          onAddToCollection={onAddToCollection}
          onMovePhotoToDatedAlbum={
            onMovePhotos
              ? async (p, targetDate) => {
                  const dateRe = /^(\d{4}-\d{2}-\d{2})/;
                  const segments = album.id.split('/');
                  const leafIdx = segments.length - 1;
                  const m = dateRe.exec(segments[leafIdx]);
                  if (!m) return;
                  const oldYear = m[1].slice(0, 4);
                  const newYear = targetDate.slice(0, 4);
                  segments[leafIdx] = segments[leafIdx].replace(dateRe, targetDate);
                  if (leafIdx > 0 && segments[leafIdx - 1] === oldYear) {
                    segments[leafIdx - 1] = newYear;
                  }
                  const targetAlbumId = segments.join('/');
                  if (targetAlbumId !== album.id) {
                    await onMovePhotos(album.id, [p.id], targetAlbumId);
                  }
                }
              : undefined
          }
          onEditedPreviewCached={(photoId) => onEditedPreviewCached?.(album.id, photoId)}
        />
      )}

      {exportItems && (
        <QuickExportModal
          items={exportItems}
          singleAlbumId={album.id}
          defaultFolderName={album.title}
          localRoot={localRoot}
          editorName={editorName}
          editorCliAvailable={album.editorCli?.available}
          onClose={() => setExportItems(null)}
          onExported={() => onExportCompleted?.()}
          onNotify={(msg, kind) => onNotify?.(msg, kind)}
        />
      )}
    </div>
  );
}
