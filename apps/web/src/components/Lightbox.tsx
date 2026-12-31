import { useEffect, useRef, useState } from 'react';
import {
  ArrowLeftRight,
  BookmarkPlus,
  CalendarClock,
  ChevronLeft,
  ChevronRight,
  Columns2,
  Crosshair,
  ExternalLink,
  FastForward,
  Film,
  Flag,
  FolderOpen,
  GalleryHorizontalEnd,
  Grid2x2,
  HardDrive,
  Image as ImageIcon,
  Loader2,
  Pause,
  Pin,
  PinOff,
  Play,
  Plus,
  RotateCcw,
  Save,
  Sparkles,
  Trash2,
  X,
  ZoomIn,
  ZoomOut,
} from 'lucide-react';
import {
  AfPointsResponse,
  BatchMetadataPatch,
  CollectionSummary,
  EditorCliInfo,
  EditorKind,
  ExportPhotoItem,
  PhotoRatingPatch,
  PhotoUnit,
} from '@eridani/shared';
import { albumMediaUrl, api, resolveMediaUrl } from '../api/client';
import { COLOR_LABEL_KEY_MAP, COLOR_LABELS } from '../utils/culling';
import { formatBytes, formatShortDate, getFileManagerLabel } from '../utils/format';
import {
  FocusPeakingColor,
  FocusPeakingOverlay,
  FocusPeakingSensitivity,
} from './FocusPeakingOverlay';
import { Histogram } from './Histogram';

function readAutoAdvance(): boolean {
  try {
    return window.localStorage.getItem('eridani.lightbox.autoAdvance') === '1';
  } catch {
    return false;
  }
}

function readShowFilmstrip(): boolean {
  try {
    const v = window.localStorage.getItem('eridani.lightbox.filmstrip');
    return v === null ? true : v === '1';
  } catch {
    return true;
  }
}

function sidecarEditorLabel(kind?: EditorKind): string {
  switch (kind) {
    case 'rapid_raw':
      return 'RapidRAW';
    case 'darktable':
      return 'Darktable';
    case 'raw_therapee':
      return 'RawTherapee';
    case 'art':
      return 'ART';
    case 'custom':
      return 'Custom';
    case 'generic':
      return 'External';
    default:
      return 'Edit';
  }
}

interface LightboxProps {
  photos: PhotoUnit[];
  index: number;
  initialCompareIndex?: number;
  coverPhotoId?: string;
  collections?: CollectionSummary[];
  editorCli?: EditorCliInfo;
  onChangeIndex: (next: number) => void;
  onClose: () => void;
  onOpenEditor: (photo: PhotoUnit) => void;
  onRevealFileManager: (photo: PhotoUnit, filename?: string) => void;
  onRatePhoto?: (photo: PhotoUnit, patch: PhotoRatingPatch) => void;
  onBatchUpdateMetadata?: (patch: BatchMetadataPatch) => Promise<void>;
  onDeletePhoto?: (photo: PhotoUnit) => Promise<void>;
  onSetAlbumCover?: (photo: PhotoUnit) => Promise<void>;
  onAddToCollection?: (collectionId: string, items: ExportPhotoItem[]) => Promise<void>;
  onEditedPreviewCached?: (photoId: string) => void;
  onMovePhotoToDatedAlbum?: (photo: PhotoUnit, targetDateCompact: string) => Promise<void>;
}

type LightboxViewMode = 'edited' | 'original' | `export:${number}`;

function readPeakingColor(): FocusPeakingColor {
  try {
    const v = window.localStorage.getItem('eridani.peaking.color');
    if (v === 'red' || v === 'green' || v === 'cyan' || v === 'amber') return v;
  } catch {
    // ignore
  }
  return 'red';
}

function readPeakingSensitivity(): FocusPeakingSensitivity {
  try {
    const v = window.localStorage.getItem('eridani.peaking.sensitivity');
    if (v === 'low' || v === 'medium' || v === 'high') return v;
  } catch {
    // ignore
  }
  return 'medium';
}

function extractAlbumDatePrefix(albumId: string): string | null {
  const leaf = albumId.split('/').pop() ?? '';
  const m = leaf.match(/^(\d{4})-?(\d{2})-?(\d{2})/);
  return m ? `${m[1]}-${m[2]}-${m[3]}` : null;
}

function extractIsoDate(iso?: string): string | null {
  if (!iso) return null;
  const m = iso.match(/^(\d{4})-(\d{2})-(\d{2})/);
  return m ? `${m[1]}-${m[2]}-${m[3]}` : null;
}

function toLocalDatetimeInputValue(iso?: string): string {
  if (!iso) return '';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return '';
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

export function Lightbox({
  photos,
  index,
  initialCompareIndex,
  coverPhotoId,
  collections,
  editorCli,
  onChangeIndex,
  onClose,
  onOpenEditor,
  onRevealFileManager,
  onRatePhoto,
  onBatchUpdateMetadata,
  onDeletePhoto,
  onSetAlbumCover,
  onAddToCollection,
  onEditedPreviewCached,
  onMovePhotoToDatedAlbum,
}: LightboxProps) {
  const [compareMode, setCompareMode] = useState<boolean>(() =>
    Boolean(
      initialCompareIndex !== undefined &&
        initialCompareIndex !== index &&
        photos[initialCompareIndex],
    ),
  );
  const [compareLayout, setCompareLayout] = useState<'2up' | '2x2'>('2up');
  const [comparePinA, setComparePinA] = useState<boolean>(false);
  const [compareIndex, setCompareIndex] = useState<number>(() =>
    initialCompareIndex !== undefined &&
    initialCompareIndex !== index &&
    photos[initialCompareIndex]
      ? initialCompareIndex
      : index + 1 < photos.length
        ? index + 1
        : Math.max(0, index - 1),
  );
  const [compareIndexC, setCompareIndexC] = useState<number>(() =>
    Math.min(photos.length - 1, index + 2),
  );
  const [compareIndexD, setCompareIndexD] = useState<number>(() =>
    Math.min(photos.length - 1, index + 3),
  );
  const [focusedPaneSlot, setFocusedPaneSlot] = useState<0 | 1 | 2 | 3>(0);
  const [zoom, setZoom] = useState(1);
  const [pan, setPan] = useState<{ x: number; y: number }>({ x: 0, y: 0 });
  const dragStateRef = useRef<{ x: number; y: number; px: number; py: number } | null>(null);
  const [isDragging, setIsDragging] = useState(false);
  const [showVideo, setShowVideo] = useState(false);
  const [newKeyword, setNewKeyword] = useState('');
  const [titleDraft, setTitleDraft] = useState('');
  const [captionDraft, setCaptionDraft] = useState('');
  const [creatorDraft, setCreatorDraft] = useState('');
  const [copyrightDraft, setCopyrightDraft] = useState('');
  const [usageTermsDraft, setUsageTermsDraft] = useState('');
  const [savingMeta, setSavingMeta] = useState(false);
  const [dateEditorOpen, setDateEditorOpen] = useState(false);
  const [dateInput, setDateInput] = useState('');
  const [shiftMinutes, setShiftMinutes] = useState(60);
  const [movingDateAlbum, setMovingDateAlbum] = useState(false);
  const [autoAdvance, setAutoAdvance] = useState<boolean>(() => readAutoAdvance());
  const [showFilmstrip, setShowFilmstrip] = useState<boolean>(() => readShowFilmstrip());
  const [focusPeaking, setFocusPeaking] = useState<boolean>(false);
  const [peakingColor, setPeakingColor] = useState<FocusPeakingColor>(() => readPeakingColor());
  const [peakingSensitivity, setPeakingSensitivity] = useState<FocusPeakingSensitivity>(() =>
    readPeakingSensitivity(),
  );
  const [showAfOverlay, setShowAfOverlay] = useState<boolean>(false);
  const [afCache, setAfCache] = useState<Record<string, AfPointsResponse>>({});
  const [slideshowActive, setSlideshowActive] = useState<boolean>(false);
  const [slideshowPaused, setSlideshowPaused] = useState<boolean>(false);
  const [slideshowIntervalSec, setSlideshowIntervalSec] = useState<number>(3);
  const [slideshowLoop, setSlideshowLoop] = useState<boolean>(true);
  const [slideshowHudVisible, setSlideshowHudVisible] = useState<boolean>(true);
  const slideshowHudTimerRef = useRef<number | null>(null);
  const [confirmTrash, setConfirmTrash] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [loadedFullUrl, setLoadedFullUrl] = useState<string | null>(null);
  const [fullLoading, setFullLoading] = useState(false);
  const [compareEditFailedIds, setCompareEditFailedIds] = useState<Set<string>>(() => new Set());
  const [targetCollectionId, setTargetCollectionId] = useState('');
  const [addingToCollection, setAddingToCollection] = useState(false);
  const undoStackRef = useRef<Array<{ photo: PhotoUnit; prev: PhotoRatingPatch }>>([]);
  const activeFilmstripRef = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    try {
      window.localStorage.setItem('eridani.lightbox.autoAdvance', autoAdvance ? '1' : '0');
    } catch {
      // ignore storage errors
    }
  }, [autoAdvance]);

  useEffect(() => {
    try {
      window.localStorage.setItem('eridani.lightbox.filmstrip', showFilmstrip ? '1' : '0');
    } catch {
      // ignore storage errors
    }
  }, [showFilmstrip]);

  useEffect(() => {
    try {
      window.localStorage.setItem('eridani.peaking.color', peakingColor);
      window.localStorage.setItem('eridani.peaking.sensitivity', peakingSensitivity);
    } catch {
      // ignore storage errors
    }
  }, [peakingColor, peakingSensitivity]);

  const compareIndices = [index, compareIndex, compareIndexC, compareIndexD];
  const activePhotoIndex =
    compareMode && photos[compareIndices[focusedPaneSlot]]
      ? compareIndices[focusedPaneSlot]
      : index;
  const photo = photos[activePhotoIndex];

  const editorName = editorCli?.editorName || 'Editor';
  const canRenderEdits = Boolean(editorCli?.available && editorCli?.supportsHeadlessRender);
  const canShowEdited = Boolean(
    photo?.hasEdits && canRenderEdits && photo?.editedThumbnailUrl,
  );
  const [viewMode, setViewMode] = useState<LightboxViewMode>(
    canShowEdited ? 'edited' : 'original',
  );
  const [loadedEditedUrl, setLoadedEditedUrl] = useState<string | null>(null);
  const [loadedPreviewUrl, setLoadedPreviewUrl] = useState<string | null>(null);
  const [previewLoadingSlow, setPreviewLoadingSlow] = useState(false);
  const [renderState, setRenderState] = useState<'idle' | 'rendering' | 'ready' | 'error'>('idle');
  const [renderError, setRenderError] = useState<string | null>(null);
  const [retryNonce, setRetryNonce] = useState(0);
  const prefetchedUrlsRef = useRef<Set<string>>(new Set());
  const onEditedPreviewCachedRef = useRef(onEditedPreviewCached);
  onEditedPreviewCachedRef.current = onEditedPreviewCached;

  const isStandaloneVideo = Boolean(
    photo &&
      photo.videoFile &&
      !photo.jpegFile &&
      !photo.otherImageFile &&
      !photo.rawFile,
  );

  const gridPlaceholderUrl =
    viewMode === 'edited' && photo?.editedPreviewCached && photo.editedThumbnailUrl
      ? resolveMediaUrl(`${photo.editedThumbnailUrl}&variant=grid`)
      : resolveMediaUrl(photo?.thumbnailUrl);
  const originalPreviewUrl = photo?.thumbnailUrl
    ? resolveMediaUrl(`${photo.thumbnailUrl}?variant=preview`)
    : undefined;
  const editedPreviewUrl = photo?.editedThumbnailUrl
    ? resolveMediaUrl(`${photo.editedThumbnailUrl}&variant=preview`)
    : undefined;

  useEffect(() => {
    setViewMode(
      photo?.hasEdits && canRenderEdits && photo?.editedThumbnailUrl
        ? 'edited'
        : 'original',
    );
    setRenderError(null);
    setRenderState('idle');
    setRetryNonce(0);
    setShowVideo(false);
    setNewKeyword('');
    setConfirmTrash(false);
    setDateEditorOpen(false);
  }, [photo?.id, canRenderEdits]);

  useEffect(() => {
    setTitleDraft(photo?.xmp?.title ?? '');
    setCaptionDraft(photo?.xmp?.caption ?? '');
    setCreatorDraft(photo?.xmp?.creator ?? '');
    setCopyrightDraft(photo?.xmp?.copyright ?? '');
    setUsageTermsDraft(photo?.xmp?.usageTerms ?? '');
    setDateInput(toLocalDatetimeInputValue(photo?.capturedAt));
  }, [
    photo?.id,
    photo?.xmp?.title,
    photo?.xmp?.caption,
    photo?.xmp?.creator,
    photo?.xmp?.copyright,
    photo?.xmp?.usageTerms,
    photo?.capturedAt,
  ]);

  // Fetch AF points lazily when Shift+A overlay is enabled (all visible compare panes or active photo)
  useEffect(() => {
    if (!showAfOverlay) return;
    const targets: PhotoUnit[] = compareMode
      ? (compareLayout === '2x2'
          ? [photos[index], photos[compareIndex], photos[compareIndexC], photos[compareIndexD]]
          : [photos[index], photos[compareIndex]]
        ).filter((p): p is PhotoUnit => Boolean(p && p.location !== 'cloud'))
      : photo && photo.location !== 'cloud'
        ? [photo]
        : [];
    const missing = targets.filter((t) => !afCache[`${t.albumId}#${t.id}`]);
    if (missing.length === 0) return;

    let cancelled = false;
    const seen = new Set<string>();
    for (const target of missing) {
      const key = `${target.albumId}#${target.id}`;
      if (seen.has(key)) continue;
      seen.add(key);
      api
        .getPhotoAfPoints(target.albumId, target.id)
        .then((res) => {
          if (!cancelled) {
            setAfCache((prev) => ({ ...prev, [key]: res }));
          }
        })
        .catch(() => {
          if (!cancelled) {
            setAfCache((prev) => ({ ...prev, [key]: { available: false, regions: [] } }));
          }
        });
    }
    return () => {
      cancelled = true;
    };
  }, [
    showAfOverlay,
    compareMode,
    compareLayout,
    index,
    compareIndex,
    compareIndexC,
    compareIndexD,
    photos,
    photo?.albumId,
    photo?.id,
    photo?.location,
    afCache,
  ]);

  useEffect(() => {
    return () => {
      if (slideshowHudTimerRef.current !== null) {
        window.clearTimeout(slideshowHudTimerRef.current);
      }
    };
  }, []);

  // Fullscreen slideshow timer
  useEffect(() => {
    if (!slideshowActive || slideshowPaused || photos.length <= 1) return;
    const id = window.setInterval(() => {
      if (index + 1 < photos.length) {
        onChangeIndex(index + 1);
      } else if (slideshowLoop) {
        onChangeIndex(0);
      } else {
        setSlideshowPaused(true);
      }
    }, slideshowIntervalSec * 1000);
    return () => window.clearInterval(id);
  }, [slideshowActive, slideshowPaused, slideshowIntervalSec, slideshowLoop, index, photos.length, onChangeIndex]);

  useEffect(() => {
    if (!compareMode) return;
    if (compareIndex === index || !photos[compareIndex]) {
      const next = index + 1 < photos.length ? index + 1 : Math.max(0, index - 1);
      setCompareIndex(next);
    }
    if (compareLayout === '2x2') {
      if (!photos[compareIndexC]) {
        setCompareIndexC(Math.min(photos.length - 1, index + 2));
      }
      if (!photos[compareIndexD]) {
        setCompareIndexD(Math.min(photos.length - 1, index + 3));
      }
    }
  }, [compareMode, compareLayout, index, compareIndex, compareIndexC, compareIndexD, photos.length]);

  const setPaneSlotIndex = (slot: 0 | 1 | 2 | 3, nextIdx: number) => {
    const clamped = Math.max(0, Math.min(photos.length - 1, nextIdx));
    if (slot === 0) {
      if (comparePinA) return;
      onChangeIndex(clamped);
    } else if (slot === 1) {
      setCompareIndex(clamped);
    } else if (slot === 2) {
      setCompareIndexC(clamped);
    } else {
      setCompareIndexD(clamped);
    }
  };

  const getPaneSlotIndex = (slot: 0 | 1 | 2 | 3): number => {
    if (slot === 0) return index;
    if (slot === 1) return compareIndex;
    if (slot === 2) return compareIndexC;
    return compareIndexD;
  };

  const markSlideshowActivity = () => {
    setSlideshowHudVisible(true);
    if (slideshowHudTimerRef.current !== null) {
      window.clearTimeout(slideshowHudTimerRef.current);
    }
    slideshowHudTimerRef.current = window.setTimeout(() => {
      setSlideshowHudVisible(false);
    }, 2200);
  };

  const resetZoom = () => {
    setZoom(1);
    setPan({ x: 0, y: 0 });
  };

  const zoomAtPoint = (
    nextZoom: number,
    clientX: number,
    clientY: number,
    containerEl: HTMLElement | null,
  ) => {
    const clamped = Math.min(6, Math.max(1, Number(nextZoom.toFixed(2))));
    if (clamped <= 1.01) {
      resetZoom();
      return;
    }
    if (containerEl) {
      const rect = containerEl.getBoundingClientRect();
      const ox = clientX - (rect.left + rect.width / 2);
      const oy = clientY - (rect.top + rect.height / 2);
      const newPanX = ox - ((ox - pan.x) / zoom) * clamped;
      const newPanY = oy - ((oy - pan.y) / zoom) * clamped;
      setZoom(clamped);
      setPan({ x: newPanX, y: newPanY });
    } else {
      setZoom(clamped);
    }
  };

  const toggleLoupe = () => {
    if (zoom > 1.05) {
      resetZoom();
    } else {
      setZoom(2.5);
      setPan({ x: 0, y: 0 });
    }
  };

  const handleDoubleClickZoom = (e: React.MouseEvent<HTMLElement>) => {
    e.stopPropagation();
    const container = e.currentTarget.parentElement;
    if (zoom > 1.05) {
      resetZoom();
    } else {
      zoomAtPoint(2.5, e.clientX, e.clientY, container);
    }
  };

  useEffect(() => {
    activeFilmstripRef.current?.scrollIntoView({
      behavior: 'smooth',
      inline: 'center',
      block: 'nearest',
    });
  }, [activePhotoIndex, showFilmstrip]);

  useEffect(() => {
    setCompareEditFailedIds(new Set());
  }, [photos.length]);

  const swapCompare = () => {
    if (!compareMode || photos.length < 2) return;
    if (comparePinA && focusedPaneSlot === 0) return;
    const otherSlot: 1 | 2 | 3 = focusedPaneSlot === 0 ? 1 : focusedPaneSlot;
    if (comparePinA) return;
    const prevPrimary = index;
    const otherIdx = getPaneSlotIndex(otherSlot);
    onChangeIndex(otherIdx);
    if (otherSlot === 1) setCompareIndex(prevPrimary);
    else if (otherSlot === 2) setCompareIndexC(prevPrimary);
    else setCompareIndexD(prevPrimary);
  };

  const applyCull = (targetPhoto: PhotoUnit, patch: PhotoRatingPatch) => {
    if (!onRatePhoto || targetPhoto.location === 'cloud') return;
    const prev: PhotoRatingPatch = {
      ...(patch.rating !== undefined ? { rating: targetPhoto.xmp?.rating ?? 0 } : {}),
      ...(patch.pickFlag !== undefined
        ? { pickFlag: targetPhoto.xmp?.pickFlag ?? 'none' }
        : {}),
      ...(patch.label !== undefined ? { label: targetPhoto.xmp?.label ?? '' } : {}),
    };
    undoStackRef.current.push({ photo: targetPhoto, prev });
    if (undoStackRef.current.length > 50) undoStackRef.current.shift();
    onRatePhoto(targetPhoto, patch);
    if (autoAdvance && !compareMode && index < photos.length - 1) {
      onChangeIndex(index + 1);
    }
  };

  const handleConfirmTrash = async () => {
    if (!photo || !onDeletePhoto || photo.location === 'cloud') return;
    setDeleting(true);
    try {
      await onDeletePhoto(photo);
      setConfirmTrash(false);
    } finally {
      setDeleting(false);
    }
  };

  useEffect(() => {
    if (!photo || viewMode !== 'edited' || !editedPreviewUrl || !canRenderEdits) {
      if (renderState === 'rendering') {
        setRenderState('idle');
      }
      return;
    }

    if (loadedEditedUrl === editedPreviewUrl && retryNonce === 0) {
      setRenderState('ready');
      return;
    }

    let cancelled = false;
    setRenderState('rendering');
    setRenderError(null);

    const img = new Image();
    img.crossOrigin = 'anonymous';
    img.onload = () => {
      if (cancelled) return;
      const done = () => {
        if (cancelled) return;
        setLoadedEditedUrl(editedPreviewUrl);
        setRenderState('ready');
        if (!photo.editedPreviewCached) {
          onEditedPreviewCachedRef.current?.(photo.id);
        }
      };
      if (typeof img.decode === 'function') {
        img.decode().catch(() => {}).finally(done);
      } else {
        done();
      }
    };
    img.onerror = () => {
      if (cancelled) return;
      setRenderState('error');
      setRenderError(`Could not render ${editorName} edit — showing original preview.`);
    };
    img.src = editedPreviewUrl;

    return () => {
      cancelled = true;
    };
  }, [
    photo?.id,
    photo?.editedPreviewCached,
    viewMode,
    editedPreviewUrl,
    canRenderEdits,
    editorName,
    retryNonce,
    loadedEditedUrl,
  ]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      const isTyping =
        target &&
        (target.tagName === 'INPUT' ||
          target.tagName === 'TEXTAREA' ||
          target.tagName === 'SELECT' ||
          target.isContentEditable);
      if (isTyping) return;

      if (e.key === 'Escape') {
        if (slideshowActive) {
          setSlideshowActive(false);
          setSlideshowPaused(false);
        } else if (compareMode) {
          setCompareMode(false);
          setFocusedPaneSlot(0);
        } else if (zoom > 1.05) {
          resetZoom();
        } else {
          onClose();
        }
      } else if (e.key === ' ' && slideshowActive) {
        e.preventDefault();
        setSlideshowPaused((p) => !p);
        markSlideshowActivity();
      } else if (e.key === 'z' || e.key === 'Z') {
        e.preventDefault();
        toggleLoupe();
      } else if (e.key === 'r' || e.key === 'R') {
        e.preventDefault();
        resetZoom();
      } else if ((e.key === 'c' || e.key === 'C') && photos.length >= 2) {
        e.preventDefault();
        setCompareMode((curr) => {
          const next = !curr;
          if (!next) setFocusedPaneSlot(0);
          else if (compareIndex === index) {
            setCompareIndex(index + 1 < photos.length ? index + 1 : Math.max(0, index - 1));
          }
          return next;
        });
      } else if (e.shiftKey && (e.key === 's' || e.key === 'S')) {
        e.preventDefault();
        setSlideshowActive((curr) => {
          const next = !curr;
          if (next) {
            setSlideshowPaused(false);
            setCompareMode(false);
            resetZoom();
            markSlideshowActivity();
          }
          return next;
        });
      } else if ((e.key === 's' || e.key === 'S') && !e.shiftKey && compareMode && photos.length >= 2) {
        e.preventDefault();
        swapCompare();
      } else if (e.key === 'ArrowLeft') {
        if (compareMode && focusedPaneSlot > 0) {
          const cur = getPaneSlotIndex(focusedPaneSlot);
          if (cur > 0) setPaneSlotIndex(focusedPaneSlot, cur - 1);
        } else if (compareMode && focusedPaneSlot === 0 && comparePinA) {
          const cur = getPaneSlotIndex(1);
          if (cur > 0) setPaneSlotIndex(1, cur - 1);
        } else if (index > 0) {
          onChangeIndex(index - 1);
        }
      } else if (e.key === 'ArrowRight') {
        if (compareMode && focusedPaneSlot > 0) {
          const cur = getPaneSlotIndex(focusedPaneSlot);
          if (cur < photos.length - 1) setPaneSlotIndex(focusedPaneSlot, cur + 1);
        } else if (compareMode && focusedPaneSlot === 0 && comparePinA) {
          const cur = getPaneSlotIndex(1);
          if (cur < photos.length - 1) setPaneSlotIndex(1, cur + 1);
        } else if (index < photos.length - 1) {
          onChangeIndex(index + 1);
        }
      } else if ((e.key === 'o' || e.key === 'O') && photo && (photo.hasEdits || (photo.exports?.length ?? 0) > 0)) {
        e.preventDefault();
        const modes: LightboxViewMode[] = [];
        if (photo.hasEdits && canShowEdited) modes.push('edited');
        modes.push('original');
        (photo.exports ?? []).forEach((exp, i) => {
          if (exp.thumbnailUrl) modes.push(`export:${i}`);
        });
        if (modes.length > 1) {
          setViewMode((curr) => {
            const idxNow = modes.indexOf(curr);
            return modes[(idxNow + 1) % modes.length];
          });
        }
      } else if (e.shiftKey && (e.key === 'a' || e.key === 'A')) {
        e.preventDefault();
        setShowAfOverlay((v) => !v);
      } else if (!e.shiftKey && (e.key === 'a' || e.key === 'A')) {
        e.preventDefault();
        setAutoAdvance((v) => !v);
      } else if (e.shiftKey && (e.key === 'f' || e.key === 'F')) {
        e.preventDefault();
        setFocusPeaking((v) => !v);
      } else if (!e.shiftKey && (e.key === 'f' || e.key === 'F')) {
        e.preventDefault();
        setShowFilmstrip((v) => !v);
      } else if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'z') {
        const last = undoStackRef.current.pop();
        if (last && onRatePhoto) {
          e.preventDefault();
          onRatePhoto(last.photo, last.prev);
        }
      } else if (
        (e.key === 'Delete' || e.key === 'Backspace') &&
        photo &&
        onDeletePhoto &&
        photo.location !== 'cloud'
      ) {
        e.preventDefault();
        setConfirmTrash(true);
      } else if (photo && onRatePhoto && photo.location !== 'cloud') {
        if (e.key >= '1' && e.key <= '5') {
          e.preventDefault();
          applyCull(photo, { rating: Number(e.key) });
        } else if (e.key === '0') {
          e.preventDefault();
          applyCull(photo, { rating: 0 });
        } else if (e.key in COLOR_LABEL_KEY_MAP) {
          e.preventDefault();
          const color = COLOR_LABEL_KEY_MAP[e.key];
          const curr = photo.xmp?.label ?? '';
          applyCull(photo, { label: curr.toLowerCase() === color.toLowerCase() ? '' : color });
        } else if (e.key === 'p' || e.key === 'P') {
          e.preventDefault();
          const nextFlag = photo.xmp?.pickFlag === 'pick' ? 'none' : 'pick';
          applyCull(photo, { pickFlag: nextFlag });
        } else if (e.key === 'x' || e.key === 'X') {
          e.preventDefault();
          const nextFlag = photo.xmp?.pickFlag === 'reject' ? 'none' : 'reject';
          applyCull(photo, { pickFlag: nextFlag });
        }
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [
    index,
    compareIndex,
    compareIndexC,
    compareIndexD,
    compareMode,
    comparePinA,
    focusedPaneSlot,
    slideshowActive,
    zoom,
    photos.length,
    photo,
    canShowEdited,
    autoAdvance,
    onChangeIndex,
    onClose,
    onRatePhoto,
    onDeletePhoto,
  ]);

  const exportsListPre = photo?.exports ?? [];
  const activeExportIdxPre = viewMode.startsWith('export:')
    ? Number(viewMode.slice('export:'.length))
    : -1;
  const activeExportPre =
    activeExportIdxPre >= 0 && activeExportIdxPre < exportsListPre.length
      ? exportsListPre[activeExportIdxPre]
      : null;

  const activeExportPreviewUrlPre = activeExportPre?.thumbnailUrl
    ? resolveMediaUrl(`${activeExportPre.thumbnailUrl}?variant=preview`)
    : undefined;
  const targetPreviewUrlPre = activeExportPreviewUrlPre ?? originalPreviewUrl;

  useEffect(() => {
    if (!targetPreviewUrlPre || isStandaloneVideo || showVideo) {
      setPreviewLoadingSlow(false);
      return;
    }
    if (loadedPreviewUrl === targetPreviewUrlPre) {
      setPreviewLoadingSlow(false);
      return;
    }
    let cancelled = false;
    setPreviewLoadingSlow(false);
    const slowTimer = window.setTimeout(() => {
      if (!cancelled) setPreviewLoadingSlow(true);
    }, 150);
    const img = new Image();
    img.crossOrigin = 'anonymous';
    img.onload = () => {
      if (cancelled) return;
      const done = () => {
        if (cancelled) return;
        window.clearTimeout(slowTimer);
        setLoadedPreviewUrl(targetPreviewUrlPre);
        setPreviewLoadingSlow(false);
      };
      if (typeof img.decode === 'function') {
        img.decode().catch(() => {}).finally(done);
      } else {
        done();
      }
    };
    img.onerror = () => {
      if (cancelled) return;
      window.clearTimeout(slowTimer);
      setPreviewLoadingSlow(false);
    };
    img.src = targetPreviewUrlPre;
    return () => {
      cancelled = true;
      window.clearTimeout(slowTimer);
    };
  }, [targetPreviewUrlPre, loadedPreviewUrl, isStandaloneVideo, showVideo]);

  // Debounced adjacent prefetch ([+1, +2, +3, -1, -2, -3] previews + next edited preview) at low priority.
  useEffect(() => {
    const controller = new AbortController();
    const timer = window.setTimeout(() => {
      const candidates = [index + 1, index + 2, index + 3, index - 1, index - 2, index - 3]
        .filter((i) => i >= 0 && i < photos.length)
        .map((i) => photos[i]);

      const queueUrl = (url: string | undefined) => {
        if (!url) return;
        if (prefetchedUrlsRef.current.has(url)) return;
        if (prefetchedUrlsRef.current.size >= 240) {
          prefetchedUrlsRef.current.clear();
        }
        prefetchedUrlsRef.current.add(url);
        const warmImg = new Image();
        warmImg.crossOrigin = 'anonymous';
        warmImg.src = url;
        fetch(url, { signal: controller.signal }).catch(() => {});
      };

      for (const item of candidates) {
        if (item.location === 'cloud' || !item.thumbnailUrl) continue;
        const sep = item.thumbnailUrl.includes('?') ? '&' : '?';
        queueUrl(resolveMediaUrl(`${item.thumbnailUrl}${sep}variant=preview&priority=low`));
      }

      const nextPhoto = index + 1 < photos.length ? photos[index + 1] : undefined;
      if (
        renderState !== 'rendering' &&
        nextPhoto &&
        nextPhoto.location !== 'cloud' &&
        nextPhoto.hasEdits &&
        !nextPhoto.editedPreviewCached &&
        canRenderEdits &&
        nextPhoto.editedThumbnailUrl
      ) {
        queueUrl(resolveMediaUrl(`${nextPhoto.editedThumbnailUrl}&variant=preview&priority=low`));
      }
    }, 80);

    return () => {
      window.clearTimeout(timer);
      controller.abort();
    };
  }, [index, photos, renderState, canRenderEdits]);

  const fullResCandidateUrl =
    photo && zoom > 1.05 && photo.location !== 'cloud' && !isStandaloneVideo && !showVideo
      ? activeExportPre?.thumbnailUrl
        ? resolveMediaUrl(`${activeExportPre.thumbnailUrl}?variant=full`)
        : viewMode === 'original' && photo.thumbnailUrl
          ? resolveMediaUrl(`${photo.thumbnailUrl}?variant=full`)
          : undefined
      : undefined;

  useEffect(() => {
    if (!fullResCandidateUrl) {
      setFullLoading(false);
      return;
    }
    if (loadedFullUrl === fullResCandidateUrl) {
      setFullLoading(false);
      return;
    }
    let cancelled = false;
    setFullLoading(true);
    const img = new Image();
    img.crossOrigin = 'anonymous';
    img.onload = () => {
      if (cancelled) return;
      setLoadedFullUrl(fullResCandidateUrl);
      setFullLoading(false);
    };
    img.onerror = () => {
      if (cancelled) return;
      setFullLoading(false);
    };
    img.src = fullResCandidateUrl;
    return () => {
      cancelled = true;
    };
  }, [fullResCandidateUrl, loadedFullUrl]);

  if (!photo) return null;

  const exportsList = exportsListPre;
  const activeExport = activeExportPre;
  const activeExportPreviewUrl = activeExport?.thumbnailUrl
    ? resolveMediaUrl(`${activeExport.thumbnailUrl}?variant=preview`)
    : undefined;

  const isDisplayingEdited =
    viewMode === 'edited' && Boolean(editedPreviewUrl) && loadedEditedUrl === editedPreviewUrl;
  const previewUrl = activeExportPreviewUrl
    ? activeExportPreviewUrl
    : isDisplayingEdited
      ? editedPreviewUrl
      : originalPreviewUrl;
  const resolvedStagePreviewUrl =
    targetPreviewUrlPre && loadedPreviewUrl === targetPreviewUrlPre
      ? targetPreviewUrlPre
      : gridPlaceholderUrl ?? targetPreviewUrlPre;
  const isDisplayingFullRes =
    Boolean(fullResCandidateUrl) && loadedFullUrl === fullResCandidateUrl;
  const displayUrl = isDisplayingFullRes
    ? fullResCandidateUrl
    : isDisplayingEdited
      ? editedPreviewUrl
      : resolvedStagePreviewUrl;
  const previewStatusText = activeExport
    ? `Export: ${activeExport.variantLabel}`
    : !photo.hasEdits
      ? photo.isStandaloneExport
        ? `Export (${photo.exportSubfolder || 'export'})`
        : 'Original (unedited)'
      : !canRenderEdits
        ? `${editorName} CLI unavailable (check Settings)`
        : renderState === 'rendering'
          ? 'Rendering…'
          : renderState === 'error'
            ? 'Render failed (showing original)'
            : isDisplayingEdited
              ? `${editorName} Edit`
              : viewMode === 'original'
                ? 'Original (unedited)'
                : 'Ready';
  const sidecarLabel = photo.hasEdits
    ? `${sidecarEditorLabel(photo.editSidecarEditor)}${
        photo.editSidecarFile ? ` (${photo.editSidecarFile.name.split('.').pop()})` : ''
      }`
    : 'Unedited';
  const attachedFiles = [
    photo.rawFile,
    photo.jpegFile,
    photo.otherImageFile,
    photo.videoFile,
    photo.editSidecarFile && photo.editSidecarFile.name !== photo.xmpFile?.name
      ? photo.editSidecarFile
      : undefined,
    photo.xmpFile,
  ].filter((f): f is NonNullable<typeof f> => Boolean(f));
  const currentRating = photo.xmp?.rating ?? 0;
  const currentFlag = photo.xmp?.pickFlag ?? 'none';
  const canCull = Boolean(onRatePhoto) && photo.location !== 'cloud';
  const videoStreamUrl =
    photo.videoFile && photo.location !== 'cloud'
      ? albumMediaUrl(photo.albumId, photo.videoFile.name)
      : undefined;

  const handleWheelZoom = (e: React.WheelEvent<HTMLElement>) => {
    if (isStandaloneVideo || showVideo) return;
    e.preventDefault();
    const delta = e.deltaY < 0 ? 0.3 : -0.3;
    zoomAtPoint(zoom + delta, e.clientX, e.clientY, e.currentTarget);
  };

  const handlePointerDown = (e: React.PointerEvent) => {
    if (zoom <= 1.01) return;
    e.stopPropagation();
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    dragStateRef.current = { x: e.clientX, y: e.clientY, px: pan.x, py: pan.y };
    setIsDragging(true);
  };

  const handlePointerMove = (e: React.PointerEvent) => {
    if (!dragStateRef.current) return;
    const dx = e.clientX - dragStateRef.current.x;
    const dy = e.clientY - dragStateRef.current.y;
    setPan({ x: dragStateRef.current.px + dx, y: dragStateRef.current.py + dy });
  };

  const handlePointerUp = () => {
    dragStateRef.current = null;
    setIsDragging(false);
  };

  const handleAddKeyword = async () => {
    const trimmed = newKeyword.trim();
    if (!trimmed || !onBatchUpdateMetadata || !canCull) return;
    setNewKeyword('');
    await onBatchUpdateMetadata({
      photoIds: [photo.id],
      addKeywords: [trimmed],
    });
  };

  const handleRemoveKeyword = async (kw: string) => {
    if (!onBatchUpdateMetadata || !canCull) return;
    await onBatchUpdateMetadata({
      photoIds: [photo.id],
      removeKeywords: [kw],
    });
  };

  const metaDirty =
    titleDraft.trim() !== (photo.xmp?.title ?? '') ||
    captionDraft.trim() !== (photo.xmp?.caption ?? '') ||
    creatorDraft.trim() !== (photo.xmp?.creator ?? '') ||
    copyrightDraft.trim() !== (photo.xmp?.copyright ?? '') ||
    usageTermsDraft.trim() !== (photo.xmp?.usageTerms ?? '');

  const handleSaveTitleCaption = async () => {
    if (!onBatchUpdateMetadata || !canCull || !photo || !metaDirty || savingMeta) return;
    setSavingMeta(true);
    try {
      await onBatchUpdateMetadata({
        photoIds: [photo.id],
        title: titleDraft.trim(),
        caption: captionDraft.trim(),
        creator: creatorDraft.trim(),
        copyright: copyrightDraft.trim(),
        usageTerms: usageTermsDraft.trim(),
      });
    } finally {
      setSavingMeta(false);
    }
  };

  const handleSaveDate = async () => {
    if (!onBatchUpdateMetadata || !canCull || !photo || !dateInput || savingMeta) return;
    const parsed = new Date(dateInput);
    if (Number.isNaN(parsed.getTime())) return;
    setSavingMeta(true);
    try {
      await onBatchUpdateMetadata({
        photoIds: [photo.id],
        dateCreated: parsed.toISOString(),
      });
      setDateEditorOpen(false);
    } finally {
      setSavingMeta(false);
    }
  };

  const handleShiftDate = async (minutesDelta: number) => {
    if (!onBatchUpdateMetadata || !canCull || !photo || !minutesDelta || savingMeta) return;
    setSavingMeta(true);
    try {
      await onBatchUpdateMetadata({
        photoIds: [photo.id],
        dateShiftSeconds: Math.round(minutesDelta * 60),
      });
    } finally {
      setSavingMeta(false);
    }
  };

  const photoIsoDate = extractIsoDate(photo.capturedAt);
  const albumDatePrefix = extractAlbumDatePrefix(photo.albumId);
  const hasDatedAlbumMismatch = Boolean(
    onMovePhotoToDatedAlbum &&
      photo.location !== 'cloud' &&
      photoIsoDate &&
      albumDatePrefix &&
      photoIsoDate !== albumDatePrefix,
  );

  const handleMoveDatedAlbum = async () => {
    if (!onMovePhotoToDatedAlbum || !photoIsoDate || !hasDatedAlbumMismatch || movingDateAlbum) {
      return;
    }
    setMovingDateAlbum(true);
    try {
      await onMovePhotoToDatedAlbum(photo, photoIsoDate);
    } finally {
      setMovingDateAlbum(false);
    }
  };

  const imgTransformStyle = {
    transform: `translate(${pan.x}px, ${pan.y}px) scale(${zoom})`,
    cursor: zoom > 1.01 ? (isDragging ? 'grabbing' : 'grab') : 'zoom-in',
    transition: isDragging ? 'none' : 'transform 120ms ease-out',
  };

  const paneUrl = (p: PhotoUnit | undefined) => {
    if (!p) return undefined;
    if (
      viewMode !== 'original' &&
      canRenderEdits &&
      p.hasEdits &&
      p.editedThumbnailUrl &&
      !compareEditFailedIds.has(p.id)
    ) {
      return resolveMediaUrl(`${p.editedThumbnailUrl}&variant=preview`);
    }
    if (zoom > 1.05 && p.location !== 'cloud' && p.thumbnailUrl) {
      return resolveMediaUrl(`${p.thumbnailUrl}?variant=full`);
    }
    return p.thumbnailUrl ? resolveMediaUrl(`${p.thumbnailUrl}?variant=preview`) : undefined;
  };

  const markCompareEditFailed = (photoId: string | undefined) => {
    if (!photoId) return;
    setCompareEditFailedIds((prev) => {
      if (prev.has(photoId)) return prev;
      const next = new Set(prev);
      next.add(photoId);
      return next;
    });
  };

  const renderAfSvg = (targetPhoto: PhotoUnit | undefined) => {
    if (!showAfOverlay || !targetPhoto) return null;
    const af = afCache[`${targetPhoto.albumId}#${targetPhoto.id}`];
    if (!af?.available || !af.regions.length) return null;
    return (
      <svg
        className="af-overlay-svg"
        viewBox="0 0 1 1"
        preserveAspectRatio="none"
        aria-hidden="true"
      >
        {af.regions.map((r, i) => {
          const stroke = r.selected
            ? '#38f08a'
            : r.kind === 'face' || r.kind === 'eye'
              ? '#facc15'
              : '#38bdf8';
          const cx = r.x + r.width * 0.5;
          const cy = r.y + r.height * 0.5;
          return (
            <g key={i}>
              <rect
                x={r.x}
                y={r.y}
                width={Math.max(0.012, r.width)}
                height={Math.max(0.012, r.height)}
                fill="none"
                stroke={stroke}
                strokeWidth={r.selected ? 2.5 : 1.75}
                vectorEffect="non-scaling-stroke"
              />
              {r.kind === 'af_point' && (
                <>
                  <line
                    x1={cx - 0.012}
                    y1={cy}
                    x2={cx + 0.012}
                    y2={cy}
                    stroke={stroke}
                    strokeWidth={1.5}
                    vectorEffect="non-scaling-stroke"
                  />
                  <line
                    x1={cx}
                    y1={cy - 0.012}
                    x2={cx}
                    y2={cy + 0.012}
                    stroke={stroke}
                    strokeWidth={1.5}
                    vectorEffect="non-scaling-stroke"
                  />
                </>
              )}
            </g>
          );
        })}
      </svg>
    );
  };

  const compareSlots: Array<{ slot: 0 | 1 | 2 | 3; label: string; color: string; photoIdx: number }> =
    compareLayout === '2x2'
      ? [
          { slot: 0, label: 'A', color: 'var(--accent)', photoIdx: index },
          { slot: 1, label: 'B', color: '#5a9ee0', photoIdx: compareIndex },
          { slot: 2, label: 'C', color: '#34d399', photoIdx: compareIndexC },
          { slot: 3, label: 'D', color: '#f59e0b', photoIdx: compareIndexD },
        ]
      : [
          { slot: 0, label: 'A', color: 'var(--accent)', photoIdx: index },
          { slot: 1, label: 'B', color: '#5a9ee0', photoIdx: compareIndex },
        ];

  return (
    <div
      className={`lightbox-backdrop ${slideshowActive ? 'slideshow-active' : ''}`}
      role="dialog"
      aria-modal="true"
      aria-label={photo.displayName}
      onMouseMove={() => {
        if (slideshowActive) markSlideshowActivity();
      }}
    >
      <div className="lightbox-stage" onClick={slideshowActive ? undefined : onClose}>
        <div className="lightbox-stage-main" onWheel={handleWheelZoom}>
        {!compareMode && index > 0 && (
          <button
            className="lightbox-nav prev"
            aria-label="Previous photo"
            onClick={(e) => {
              e.stopPropagation();
              onChangeIndex(index - 1);
            }}
          >
            <ChevronLeft size={20} />
          </button>
        )}

        {compareMode && photos.length >= 2 ? (
          <div
            className={`lightbox-compare-grid ${compareLayout === '2x2' ? 'grid-2x2' : ''}`}
            onClick={(e) => e.stopPropagation()}
            onPointerMove={handlePointerMove}
            onPointerUp={handlePointerUp}
            onPointerLeave={handlePointerUp}
          >
            {compareSlots.map(({ slot, label, color, photoIdx }) => {
              const p = photos[photoIdx];
              const pUrl = paneUrl(p);
              const isPinned = slot === 0 && comparePinA;
              return (
                <div
                  key={slot}
                  className={`lightbox-compare-pane ${focusedPaneSlot === slot ? 'focused' : ''} ${isPinned ? 'pinned' : ''}`}
                  onClick={() => setFocusedPaneSlot(slot)}
                  onPointerDown={handlePointerDown}
                >
                  {pUrl ? (
                    <div className="lightbox-img-stage-wrap" style={imgTransformStyle}>
                      <img
                        src={pUrl}
                        alt={p?.displayName}
                        crossOrigin="anonymous"
                        onDoubleClick={handleDoubleClickZoom}
                        onError={() => {
                          if (viewMode !== 'original' && p?.hasEdits) {
                            markCompareEditFailed(p.id);
                          }
                        }}
                        draggable={false}
                      />
                      <FocusPeakingOverlay
                        imageUrl={pUrl}
                        enabled={focusPeaking}
                        color={peakingColor}
                        sensitivity={peakingSensitivity}
                      />
                      {renderAfSvg(p)}
                    </div>
                  ) : (
                    <div style={{ color: 'var(--text-secondary)' }}>Preview unavailable</div>
                  )}
                  <div className="lightbox-pane-hud">
                    <span className="filmstrip-badge" style={{ position: 'static', color }}>
                      {label}
                      {isPinned ? ' 📌' : ''}
                    </span>
                    <span className="mono">{p?.displayName}</span>
                    {p?.xmp?.rating ? (
                      <span className="stars">{'★'.repeat(p.xmp.rating)}</span>
                    ) : null}
                    {p?.xmp?.pickFlag === 'pick' && (
                      <span style={{ color: 'var(--status-synced)' }}>Pick</span>
                    )}
                  </div>
                  {!isPinned && photoIdx > 0 && (
                    <button
                      className="lightbox-pane-nav prev"
                      aria-label={`Previous ${label} photo`}
                      onClick={(e) => {
                        e.stopPropagation();
                        setPaneSlotIndex(slot, photoIdx - 1);
                      }}
                    >
                      <ChevronLeft size={16} />
                    </button>
                  )}
                  {!isPinned && photoIdx < photos.length - 1 && (
                    <button
                      className="lightbox-pane-nav next"
                      aria-label={`Next ${label} photo`}
                      onClick={(e) => {
                        e.stopPropagation();
                        setPaneSlotIndex(slot, photoIdx + 1);
                      }}
                    >
                      <ChevronRight size={16} />
                    </button>
                  )}
                </div>
              );
            })}
          </div>
        ) : (isStandaloneVideo || showVideo) && videoStreamUrl ? (
          <video
            src={videoStreamUrl}
            controls
            playsInline
            autoPlay
            className="lightbox-video"
            onClick={(e) => e.stopPropagation()}
          />
        ) : previewUrl ? (
          <div
            className="lightbox-zoom-viewport"
            onClick={(e) => e.stopPropagation()}
            onPointerDown={handlePointerDown}
            onPointerMove={handlePointerMove}
            onPointerUp={handlePointerUp}
            onPointerLeave={handlePointerUp}
          >
            <div className="lightbox-img-stage-wrap" style={imgTransformStyle}>
              <img
                key={slideshowActive ? photo.id : 'single'}
                className={slideshowActive ? 'slideshow-fade-in' : undefined}
                src={displayUrl}
                alt={photo.displayName}
                crossOrigin="anonymous"
                onDoubleClick={handleDoubleClickZoom}
                draggable={false}
              />
              <FocusPeakingOverlay
                imageUrl={displayUrl}
                enabled={focusPeaking}
                color={peakingColor}
                sensitivity={peakingSensitivity}
              />
              {renderAfSvg(photo)}
            </div>
          </div>
        ) : (
          <div style={{ color: 'var(--text-secondary)' }}>Preview unavailable (cloud-only file)</div>
        )}

        {slideshowActive && (
          <div
            className={`slideshow-hud ${slideshowHudVisible ? 'visible' : 'hidden'}`}
            onClick={(e) => e.stopPropagation()}
          >
            <button
              type="button"
              className="btn btn-sm btn-primary"
              onClick={() => setSlideshowPaused((p) => !p)}
              title="Play / Pause slideshow (Space)"
            >
              {slideshowPaused ? <Play size={13} /> : <Pause size={13} />}
              {slideshowPaused ? 'Resume' : 'Pause'}
            </button>
            <div className="segmented" role="group" aria-label="Slideshow interval">
              {[2, 3, 5, 10].map((sec) => (
                <button
                  key={sec}
                  type="button"
                  className={slideshowIntervalSec === sec ? 'active' : ''}
                  onClick={() => setSlideshowIntervalSec(sec)}
                >
                  {sec}s
                </button>
              ))}
            </div>
            <button
              type="button"
              className={`btn btn-sm ${slideshowLoop ? 'btn-primary' : ''}`}
              onClick={() => setSlideshowLoop((v) => !v)}
            >
              Loop
            </button>
            <span className="mono" style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
              {index + 1} / {photos.length}
            </span>
            <button
              type="button"
              className="btn btn-sm"
              onClick={() => {
                setSlideshowActive(false);
                setSlideshowPaused(false);
              }}
            >
              <X size={13} />
              Exit
            </button>
          </div>
        )}

        <div className="lightbox-mode-bar" onClick={(e) => e.stopPropagation()}>
          {photo.location === 'cloud' && photo.proxyCached && (
            <span className="proxy-pill">
              <HardDrive size={11} /> Offline Proxy
            </span>
          )}

          {(photo.hasEdits || exportsList.length > 0) && !isStandaloneVideo && (
            <>
              <div className="segmented" role="group" aria-label="Preview mode">
                {photo.hasEdits && (
                  <button
                    type="button"
                    className={viewMode === 'edited' && canShowEdited ? 'active' : ''}
                    disabled={!canShowEdited}
                    title={
                      canShowEdited
                        ? `Show ${editorName} edited preview (key O)`
                        : `${editorName} CLI unavailable — configure in Settings`
                    }
                    onClick={() => setViewMode('edited')}
                  >
                    Edited
                  </button>
                )}
                <button
                  type="button"
                  className={
                    viewMode === 'original' || (viewMode === 'edited' && !canShowEdited)
                      ? 'active'
                      : ''
                  }
                  title="Show original unedited preview (key O)"
                  onClick={() => setViewMode('original')}
                >
                  Original
                </button>
                {exportsList.length > 0 && exportsList.length <= 3 &&
                  exportsList.map((exp, idx) => (
                    <button
                      key={exp.file.name}
                      type="button"
                      disabled={!exp.thumbnailUrl}
                      className={viewMode === `export:${idx}` ? 'active' : ''}
                      title={`${exp.file.name} (key O)`}
                      onClick={() => setViewMode(`export:${idx}`)}
                    >
                      {exp.variantLabel}
                    </button>
                  ))}
              </div>
              {exportsList.length > 3 && (
                <select
                  className="select lightbox-export-select"
                  aria-label="Select export version"
                  value={viewMode.startsWith('export:') ? viewMode : ''}
                  onChange={(e) => {
                    if (e.target.value) setViewMode(e.target.value as LightboxViewMode);
                    else setViewMode('original');
                  }}
                >
                  <option value="">Exports ({exportsList.length})</option>
                  {exportsList.map((exp, idx) => (
                    <option
                      key={exp.file.name}
                      value={`export:${idx}`}
                      disabled={!exp.thumbnailUrl}
                    >
                      {exp.variantLabel}
                    </option>
                  ))}
                </select>
              )}
              <kbd className="keycap">O</kbd>
            </>
          )}

          {!isStandaloneVideo && videoStreamUrl && (
            <button
              type="button"
              className={`btn btn-sm ${showVideo ? 'btn-primary' : ''}`}
              onClick={() => setShowVideo((v) => !v)}
            >
              <Film size={13} />
              {showVideo ? 'Still' : 'Play Video'}
            </button>
          )}

          {!isStandaloneVideo && !showVideo && (
            <button
              type="button"
              className="btn btn-sm"
              onClick={toggleLoupe}
              title="Toggle 100% loupe zoom (key Z, scroll to zoom, R to reset)"
            >
              {zoom > 1.05 ? <ZoomOut size={13} /> : <ZoomIn size={13} />}
              {zoom > 1.05 ? `${Math.round(zoom * 100)}%` : 'Loupe'}
            </button>
          )}

          {photos.length >= 2 && (
            <button
              type="button"
              className={`btn btn-sm ${compareMode ? 'btn-primary' : ''}`}
              onClick={() => {
                setCompareMode((curr) => {
                  const next = !curr;
                  if (!next) setFocusedPaneSlot(0);
                  else if (compareIndex === index) {
                    setCompareIndex(index + 1 < photos.length ? index + 1 : Math.max(0, index - 1));
                  }
                  return next;
                });
              }}
              title="Side-by-side compare (key C)"
            >
              <Columns2 size={13} />
              Compare
            </button>
          )}

          {compareMode && (
            <>
              <button
                type="button"
                className={`btn btn-sm ${compareLayout === '2x2' ? 'btn-primary' : ''}`}
                onClick={() => setCompareLayout((v) => (v === '2x2' ? '2up' : '2x2'))}
                title="Toggle 2-up / 2×2 compare grid"
              >
                <Grid2x2 size={13} />
                {compareLayout === '2x2' ? '2×2' : '2-up'}
              </button>
              <button
                type="button"
                className={`btn btn-sm ${comparePinA ? 'btn-primary' : ''}`}
                onClick={() => setComparePinA((v) => !v)}
                title="Pin reference photo A while stepping candidates"
              >
                {comparePinA ? <Pin size={13} /> : <PinOff size={13} />}
                Pin A
              </button>
              <button
                type="button"
                className="btn btn-sm"
                disabled={comparePinA}
                onClick={swapCompare}
                title="Swap focused photo with A (key S)"
              >
                <ArrowLeftRight size={13} />
                Swap
              </button>
            </>
          )}

          {!isStandaloneVideo && !showVideo && (
            <>
              <button
                type="button"
                className={`btn btn-sm ${focusPeaking ? 'btn-primary' : ''}`}
                onClick={() => setFocusPeaking((v) => !v)}
                title="Toggle focus peaking overlay (Shift+F)"
              >
                <Sparkles size={13} />
                Peaking
              </button>
              {focusPeaking && (
                <div className="peaking-popover" role="group" aria-label="Focus peaking options">
                  {(['red', 'green', 'cyan', 'amber'] as FocusPeakingColor[]).map((c) => (
                    <button
                      key={c}
                      type="button"
                      className={`peaking-swatch ${c} ${peakingColor === c ? 'active' : ''}`}
                      title={`Peaking color: ${c}`}
                      onClick={() => setPeakingColor(c)}
                    />
                  ))}
                  <select
                    className="select peaking-sens-select"
                    aria-label="Focus peaking sensitivity"
                    value={peakingSensitivity}
                    onChange={(e) => setPeakingSensitivity(e.target.value as FocusPeakingSensitivity)}
                  >
                    <option value="low">Low</option>
                    <option value="medium">Med</option>
                    <option value="high">High</option>
                  </select>
                </div>
              )}
              <button
                type="button"
                className={`btn btn-sm ${showAfOverlay ? 'btn-primary' : ''}`}
                disabled={photo.location === 'cloud'}
                onClick={() => setShowAfOverlay((v) => !v)}
                title="Toggle AF points & face/eye boxes (Shift+A)"
              >
                <Crosshair size={13} />
                AF
              </button>
            </>
          )}

          {photos.length > 1 && !compareMode && (
            <button
              type="button"
              className={`btn btn-sm ${slideshowActive ? 'btn-primary' : ''}`}
              onClick={() => {
                setSlideshowActive((v) => {
                  const next = !v;
                  if (next) {
                    setSlideshowPaused(false);
                    resetZoom();
                    markSlideshowActivity();
                  }
                  return next;
                });
              }}
              title="Fullscreen slideshow (Shift+S)"
            >
              <Play size={13} />
              Show
            </button>
          )}

          {canCull && !compareMode && (
            <button
              type="button"
              className={`btn btn-sm ${autoAdvance ? 'btn-primary' : ''}`}
              onClick={() => setAutoAdvance((v) => !v)}
              title="Auto-advance to next photo after rating or flagging (key A)"
            >
              <FastForward size={13} />
              Auto-Advance
            </button>
          )}

          {photos.length > 1 && (
            <button
              type="button"
              className={`btn btn-sm ${showFilmstrip ? 'btn-primary' : ''}`}
              onClick={() => setShowFilmstrip((v) => !v)}
              title="Toggle filmstrip (key F)"
            >
              <GalleryHorizontalEnd size={13} />
              Strip
            </button>
          )}

          {zoom > 1.05 && fullLoading && (
            <span className="lightbox-render-pill">
              <Loader2 size={12} className="spin" />
              Loading 1:1…
            </span>
          )}

          {zoom > 1.05 && !fullLoading && isDisplayingFullRes && (
            <span className="loupe-hd-pill" title="Viewing full-resolution source">
              1:1 HD
            </span>
          )}

          {previewLoadingSlow && !isDisplayingEdited && !isDisplayingFullRes && renderState !== 'rendering' && (
            <span className="lightbox-render-pill">
              <Loader2 size={12} className="spin" />
              Loading preview…
            </span>
          )}

          {renderState === 'rendering' && (
            <span className="lightbox-render-pill">
              <Loader2 size={12} className="spin" />
              Rendering {editorName} edit…
            </span>
          )}

          {renderState === 'error' && (
            <span className="lightbox-render-error">
              Edit render failed
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                style={{ padding: '2px 6px', height: 'auto' }}
                onClick={() => setRetryNonce((n) => n + 1)}
              >
                <RotateCcw size={11} />
                Retry
              </button>
            </span>
          )}
        </div>

        {!compareMode && index < photos.length - 1 && (
          <button
            className="lightbox-nav next"
            aria-label="Next photo"
            onClick={(e) => {
              e.stopPropagation();
              onChangeIndex(index + 1);
            }}
          >
            <ChevronRight size={20} />
          </button>
        )}
        </div>

        {showFilmstrip && photos.length > 1 && (
          <div
            className="lightbox-filmstrip"
            role="listbox"
            aria-label="Album filmstrip"
            onClick={(e) => e.stopPropagation()}
          >
            {photos.map((item, idx) => {
              const isPrimary = idx === index;
              const isSecondary = compareMode && idx === compareIndex;
              const isSlotC = compareMode && compareLayout === '2x2' && idx === compareIndexC;
              const isSlotD = compareMode && compareLayout === '2x2' && idx === compareIndexD;
              const isAnyCompare = isPrimary || isSecondary || isSlotC || isSlotD;
              const isActiveScroll = idx === activePhotoIndex;
              const thumb = item.editedPreviewCached && item.editedThumbnailUrl
                ? resolveMediaUrl(`${item.editedThumbnailUrl}&variant=grid`)
                : resolveMediaUrl(item.thumbnailUrl);
              const colorLbl = item.xmp?.label?.toLowerCase();
              const badgeLabel = compareMode
                ? isPrimary
                  ? 'A'
                  : isSecondary
                    ? 'B'
                    : isSlotC
                      ? 'C'
                      : isSlotD
                        ? 'D'
                        : null
                : null;
              return (
                <button
                  key={item.id}
                  ref={isActiveScroll ? activeFilmstripRef : null}
                  type="button"
                  role="option"
                  aria-selected={isAnyCompare}
                  className={`filmstrip-item ${isPrimary ? 'active' : ''} ${isSecondary || isSlotC || isSlotD ? 'compare-secondary' : ''} ${item.xmp?.pickFlag === 'reject' ? 'rejected' : ''}`}
                  title={item.displayName}
                  onClick={() => {
                    if (compareMode) {
                      const targetSlot: 0 | 1 | 2 | 3 =
                        focusedPaneSlot === 0 && comparePinA ? 1 : focusedPaneSlot;
                      setPaneSlotIndex(targetSlot, idx);
                    } else {
                      onChangeIndex(idx);
                    }
                  }}
                >
                  {thumb ? (
                    <img src={thumb} alt={item.displayName} loading="lazy" />
                  ) : (
                    <HardDrive size={14} style={{ opacity: 0.45 }} />
                  )}
                  {badgeLabel && <span className="filmstrip-badge">{badgeLabel}</span>}
                  {(item.xmp?.rating || item.xmp?.pickFlag === 'pick' || colorLbl) && (
                    <span className="filmstrip-meta">
                      {colorLbl && ['red', 'yellow', 'green', 'blue', 'purple'].includes(colorLbl) && (
                        <span className={`color-label-dot ${colorLbl}`} style={{ width: 6, height: 6 }} />
                      )}
                      {item.xmp?.pickFlag === 'pick' && <span className="filmstrip-pick-dot" />}
                      {item.xmp?.rating ? <span>{item.xmp.rating}★</span> : null}
                    </span>
                  )}
                </button>
              );
            })}
          </div>
        )}
      </div>

      <aside className="lightbox-panel">
        <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between' }}>
          <div>
            <div className="mono" style={{ fontSize: 15, fontWeight: 600 }}>
              {photo.displayName}
            </div>
            <div style={{ fontSize: 12, color: 'var(--text-muted)' }}>
              {index + 1} of {photos.length}
            </div>
          </div>
          <button className="btn btn-ghost btn-sm" onClick={onClose} aria-label="Close lightbox">
            <X size={16} />
          </button>
        </div>

        <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
          <button
            className="btn btn-primary"
            onClick={() => onOpenEditor(photo)}
            disabled={photo.location === 'cloud'}
          >
            <ExternalLink size={14} />
            Open in {editorName}
          </button>
          <button
            className="btn"
            onClick={() => onRevealFileManager(photo)}
            disabled={photo.location === 'cloud'}
          >
            <FolderOpen size={14} />
            Reveal in {getFileManagerLabel()}
          </button>
          {onSetAlbumCover && (
            <button
              type="button"
              className={`btn ${coverPhotoId === photo.id ? 'btn-primary' : ''}`}
              disabled={photo.location === 'cloud'}
              onClick={() => void onSetAlbumCover(photo)}
            >
              <ImageIcon size={14} />
              {coverPhotoId === photo.id ? 'Album Cover ★' : 'Set as Album Cover'}
            </button>
          )}
          {onAddToCollection && (collections?.length ?? 0) > 0 && (
            <div style={{ display: 'flex', gap: 6, alignItems: 'center' }}>
              <select
                className="select"
                style={{ flex: 1, fontSize: 12, padding: '5px 8px' }}
                value={targetCollectionId}
                disabled={addingToCollection}
                onChange={(e) => setTargetCollectionId(e.target.value)}
                aria-label="Add photo to collection"
              >
                <option value="">Add to collection…</option>
                {(collections ?? []).map((c) => (
                  <option key={c.id} value={c.id}>
                    {c.name}
                  </option>
                ))}
              </select>
              <button
                type="button"
                className="btn btn-sm"
                disabled={!targetCollectionId || addingToCollection}
                onClick={async () => {
                  if (!targetCollectionId) return;
                  setAddingToCollection(true);
                  try {
                    await onAddToCollection(targetCollectionId, [
                      { albumId: photo.albumId, photoId: photo.id },
                    ]);
                    setTargetCollectionId('');
                  } finally {
                    setAddingToCollection(false);
                  }
                }}
                title="Add to selected collection"
              >
                <BookmarkPlus size={13} />
                {addingToCollection ? '…' : 'Add'}
              </button>
            </div>
          )}
        </div>

        <div className="inspector-section">
          <div className="inspector-label">Culling (Writes .xmp)</div>
          <div className="cull-controls">
            <div className="cull-stars" role="group" aria-label="Star rating">
              {[1, 2, 3, 4, 5].map((n) => (
                <button
                  key={n}
                  type="button"
                  disabled={!canCull}
                  className={`cull-star-btn ${currentRating >= n ? 'active' : ''}`}
                  title={`Rate ${n} star${n === 1 ? '' : 's'} (key ${n})`}
                  onClick={() => applyCull(photo, { rating: currentRating === n ? 0 : n })}
                >
                  ★
                </button>
              ))}
              {currentRating > 0 && canCull && (
                <button
                  type="button"
                  className="cull-clear-btn"
                  title="Clear rating (key 0)"
                  onClick={() => applyCull(photo, { rating: 0 })}
                >
                  0
                </button>
              )}
            </div>

            <div className="cull-flags" role="group" aria-label="Pick or reject flag">
              <button
                type="button"
                disabled={!canCull}
                className={`btn btn-sm cull-flag-btn ${currentFlag === 'pick' ? 'pick' : ''}`}
                title="Toggle Pick (key P)"
                onClick={() =>
                  applyCull(photo, { pickFlag: currentFlag === 'pick' ? 'none' : 'pick' })
                }
              >
                <Flag size={13} />
                Pick
                <kbd className="keycap">P</kbd>
              </button>
              <button
                type="button"
                disabled={!canCull}
                className={`btn btn-sm cull-flag-btn ${currentFlag === 'reject' ? 'reject' : ''}`}
                title="Toggle Reject (key X)"
                onClick={() =>
                  applyCull(photo, { pickFlag: currentFlag === 'reject' ? 'none' : 'reject' })
                }
              >
                Reject
                <kbd className="keycap">X</kbd>
              </button>
            </div>

            <div className="cull-color-row" role="group" aria-label="Color label">
              {COLOR_LABELS.map((color, idx) => {
                const isActive = (photo.xmp?.label ?? '').toLowerCase() === color.toLowerCase();
                const keyHint = idx < 4 ? ` (key ${6 + idx})` : '';
                return (
                  <button
                    key={color}
                    type="button"
                    disabled={!canCull}
                    className={`cull-color-btn ${isActive ? 'active' : ''}`}
                    title={`${color}${keyHint}`}
                    onClick={() => applyCull(photo, { label: isActive ? '' : color })}
                  >
                    <span className={`color-label-dot ${color.toLowerCase()}`} />
                    {color}
                  </button>
                );
              })}
              {photo.xmp?.label && canCull && (
                <button
                  type="button"
                  className="cull-clear-btn"
                  title="Clear color label"
                  onClick={() => applyCull(photo, { label: '' })}
                >
                  ×
                </button>
              )}
            </div>

            {onDeletePhoto && (
              confirmTrash ? (
                <div className="lightbox-trash-confirm">
                  <div>
                    Move <strong>{photo.displayName}</strong> and its grouped files to{' '}
                    <span className="mono">.eridani/trash/</span>?
                  </div>
                  <div style={{ display: 'flex', gap: 6 }}>
                    <button
                      type="button"
                      className="btn btn-sm"
                      disabled={deleting}
                      onClick={() => setConfirmTrash(false)}
                    >
                      Cancel
                    </button>
                    <button
                      type="button"
                      className="btn btn-danger btn-sm"
                      disabled={deleting}
                      onClick={handleConfirmTrash}
                    >
                      <Trash2 size={12} />
                      {deleting ? 'Moving…' : 'Confirm Trash'}
                    </button>
                  </div>
                </div>
              ) : (
                <button
                  type="button"
                  className="btn btn-danger btn-sm"
                  disabled={!canCull}
                  onClick={() => setConfirmTrash(true)}
                  title="Move grouped photo unit to .eridani/trash/ (Delete)"
                >
                  <Trash2 size={13} />
                  Move to Trash
                </button>
              )
            )}

            <div className="cull-hint">
              <kbd className="keycap">1–5</kbd> rate · <kbd className="keycap">6–9</kbd> label ·{' '}
              <kbd className="keycap">P</kbd>/<kbd className="keycap">X</kbd> flag ·{' '}
              <kbd className="keycap">A</kbd> auto · <kbd className="keycap">⌘Z</kbd> undo ·{' '}
              <kbd className="keycap">Z</kbd> loupe · <kbd className="keycap">C</kbd> compare ·{' '}
              <kbd className="keycap">F</kbd> strip · <kbd className="keycap">O</kbd> edit ·{' '}
              <kbd className="keycap">⇧F</kbd> peak · <kbd className="keycap">⇧A</kbd> AF ·{' '}
              <kbd className="keycap">⇧S</kbd> show
            </div>
          </div>
        </div>

        {!isStandaloneVideo && !showVideo && previewUrl && (
          <div className="inspector-section">
            <div className="inspector-label">Histogram</div>
            <Histogram imageUrl={previewUrl} />
          </div>
        )}

        <div className="inspector-section">
          <div className="inspector-label">Exposure &amp; Capture</div>
          <div className="kv-row">
            <span className="kv-key">Captured</span>
            <span className="kv-val mono" style={{ display: 'inline-flex', alignItems: 'center', gap: 6, flexWrap: 'wrap', justifyContent: 'flex-end' }}>
              {formatShortDate(photo.capturedAt)}
              {photo.dateOverridden && (
                <span className="manual-date-badge" title="Capture date overridden via XMP">
                  Manual date
                </span>
              )}
              {canCull && onBatchUpdateMetadata && (
                <button
                  type="button"
                  className="btn btn-ghost btn-sm"
                  style={{ padding: '1px 5px', height: 'auto' }}
                  title="Edit or shift capture date"
                  onClick={() => setDateEditorOpen((v) => !v)}
                >
                  <CalendarClock size={12} />
                </button>
              )}
            </span>
          </div>
          {dateEditorOpen && canCull && onBatchUpdateMetadata && (
            <div className="date-editor-box">
              <input
                type="datetime-local"
                className="input"
                style={{ fontSize: 12, padding: '4px 6px' }}
                value={dateInput}
                disabled={savingMeta}
                onChange={(e) => setDateInput(e.target.value)}
              />
              <div style={{ display: 'flex', gap: 6 }}>
                <button
                  type="button"
                  className="btn btn-primary btn-sm"
                  disabled={savingMeta || !dateInput}
                  onClick={() => void handleSaveDate()}
                >
                  Save Date
                </button>
                <button
                  type="button"
                  className="btn btn-sm"
                  onClick={() => setDateEditorOpen(false)}
                >
                  Cancel
                </button>
              </div>
              <div style={{ display: 'flex', gap: 6, alignItems: 'center', marginTop: 4 }}>
                <input
                  type="number"
                  className="input"
                  style={{ width: 68, fontSize: 12, padding: '3px 6px' }}
                  value={shiftMinutes}
                  min={1}
                  onChange={(e) => setShiftMinutes(Math.max(1, Number(e.target.value) || 0))}
                  aria-label="Shift minutes"
                />
                <span style={{ fontSize: 11, color: 'var(--text-muted)' }}>min</span>
                <button
                  type="button"
                  className="btn btn-sm"
                  disabled={savingMeta}
                  onClick={() => void handleShiftDate(-shiftMinutes)}
                >
                  − Shift
                </button>
                <button
                  type="button"
                  className="btn btn-sm"
                  disabled={savingMeta}
                  onClick={() => void handleShiftDate(shiftMinutes)}
                >
                  + Shift
                </button>
              </div>
            </div>
          )}
          {hasDatedAlbumMismatch && (
            <button
              type="button"
              className="btn btn-sm"
              style={{ marginTop: 4, width: '100%' }}
              disabled={movingDateAlbum}
              onClick={() => void handleMoveDatedAlbum()}
            >
              <CalendarClock size={12} />
              {movingDateAlbum
                ? 'Moving…'
                : `Move to matching dated album (${photoIsoDate})?`}
            </button>
          )}
          {photo.exif?.width && photo.exif?.height && (
            <div className="kv-row">
              <span className="kv-key">Dimensions</span>
              <span className="kv-val mono">
                {photo.exif.width} × {photo.exif.height} (
                {((photo.exif.width * photo.exif.height) / 1_000_000).toFixed(1)} MP)
              </span>
            </div>
          )}
          {photo.exif?.cameraModel && (
            <div className="kv-row">
              <span className="kv-key">Camera</span>
              <span className="kv-val">{photo.exif.cameraModel}</span>
            </div>
          )}
          {photo.exif?.lensModel && (
            <div className="kv-row">
              <span className="kv-key">Lens</span>
              <span className="kv-val">{photo.exif.lensModel}</span>
            </div>
          )}
          {(photo.exif?.focalLength || photo.exif?.aperture || photo.exif?.shutterSpeed || photo.exif?.iso) && (
            <div className="kv-row">
              <span className="kv-key">Settings</span>
              <span className="kv-val mono">
                {[
                  photo.exif?.focalLength,
                  photo.exif?.aperture,
                  photo.exif?.shutterSpeed,
                  photo.exif?.iso ? `ISO ${photo.exif.iso}` : undefined,
                ]
                  .filter(Boolean)
                  .join(' · ')}
              </span>
            </div>
          )}
          {photo.exif?.focalLength35mm && (
            <div className="kv-row">
              <span className="kv-key">35mm Eq.</span>
              <span className="kv-val mono">{photo.exif.focalLength35mm}</span>
            </div>
          )}
          {photo.exif?.exposureBias && (
            <div className="kv-row">
              <span className="kv-key">Exp. Bias</span>
              <span className="kv-val mono">{photo.exif.exposureBias}</span>
            </div>
          )}
          {photo.exif?.exposureProgram && (
            <div className="kv-row">
              <span className="kv-key">Program</span>
              <span className="kv-val">{photo.exif.exposureProgram}</span>
            </div>
          )}
          {photo.exif?.meteringMode && (
            <div className="kv-row">
              <span className="kv-key">Metering</span>
              <span className="kv-val">{photo.exif.meteringMode}</span>
            </div>
          )}
          {photo.exif?.whiteBalance && (
            <div className="kv-row">
              <span className="kv-key">White Bal.</span>
              <span className="kv-val">{photo.exif.whiteBalance}</span>
            </div>
          )}
          {photo.exif?.flash && (
            <div className="kv-row">
              <span className="kv-key">Flash</span>
              <span className="kv-val">{photo.exif.flash}</span>
            </div>
          )}
          {photo.exif?.colorSpace && (
            <div className="kv-row">
              <span className="kv-key">Color Space</span>
              <span className="kv-val">{photo.exif.colorSpace}</span>
            </div>
          )}
          <div className="kv-row">
            <span className="kv-key">Location</span>
            <span className="kv-val mono">
              {photo.location === 'both'
                ? 'Local + Cloud'
                : photo.location === 'local'
                  ? 'Local only'
                  : 'Cloud only'}
            </span>
          </div>
        </div>

        <div className="inspector-section">
          <div className="inspector-label">Edit &amp; XMP Sidecars</div>
          <div className="kv-row">
            <span className="kv-key">Edit Status</span>
            <span className="kv-val" style={{ color: photo.hasEdits ? 'var(--accent)' : undefined }}>
              {sidecarLabel}
            </span>
          </div>
          <div className="kv-row">
            <span className="kv-key">Preview</span>
            <span
              className="kv-val"
              style={{
                color:
                  renderState === 'error'
                    ? 'var(--status-danger)'
                    : isDisplayingEdited
                      ? 'var(--status-synced)'
                      : undefined,
              }}
            >
              {previewStatusText}
            </span>
          </div>
          {renderError && (
            <div style={{ fontSize: 12, color: 'var(--status-danger)', display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8 }}>
              <span>{renderError}</span>
              <button
                type="button"
                className="btn btn-sm"
                onClick={() => setRetryNonce((n) => n + 1)}
              >
                <RotateCcw size={12} />
                Retry
              </button>
            </div>
          )}
          {canCull && onBatchUpdateMetadata && (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 6, marginTop: 8 }}>
              <input
                className="input keyword-add-input"
                placeholder="Title"
                aria-label="Photo title"
                value={titleDraft}
                disabled={savingMeta}
                onChange={(e) => setTitleDraft(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter') {
                    e.preventDefault();
                    void handleSaveTitleCaption();
                  }
                }}
              />
              <textarea
                className="input keyword-add-input"
                style={{ resize: 'vertical', minHeight: 46, fontFamily: 'inherit' }}
                rows={2}
                placeholder="Caption / description"
                aria-label="Photo caption"
                value={captionDraft}
                disabled={savingMeta}
                onChange={(e) => setCaptionDraft(e.target.value)}
              />
              <input
                className="input keyword-add-input"
                placeholder="Creator / Photographer"
                aria-label="Photo creator"
                value={creatorDraft}
                disabled={savingMeta}
                onChange={(e) => setCreatorDraft(e.target.value)}
              />
              <input
                className="input keyword-add-input"
                placeholder="Copyright notice"
                aria-label="Photo copyright"
                value={copyrightDraft}
                disabled={savingMeta}
                onChange={(e) => setCopyrightDraft(e.target.value)}
              />
              <input
                className="input keyword-add-input"
                placeholder="Usage terms / license"
                aria-label="Photo usage terms"
                value={usageTermsDraft}
                disabled={savingMeta}
                onChange={(e) => setUsageTermsDraft(e.target.value)}
              />
              {metaDirty && (
                <button
                  type="button"
                  className="btn btn-primary btn-sm"
                  style={{ alignSelf: 'flex-end' }}
                  disabled={!canCull || savingMeta}
                  onClick={() => void handleSaveTitleCaption()}
                >
                  <Save size={12} />
                  {savingMeta ? 'Saving…' : 'Save'}
                </button>
              )}
            </div>
          )}
          <div style={{ display: 'flex', flexWrap: 'wrap', gap: 5, marginTop: 6 }}>
            {(photo.xmp?.keywords ?? []).map((kw) => (
              <span key={kw} className="cat-tag keyword-removable">
                {kw}
                {canCull && onBatchUpdateMetadata && (
                  <button
                    type="button"
                    className="keyword-remove-btn"
                    aria-label={`Remove keyword ${kw}`}
                    onClick={() => handleRemoveKeyword(kw)}
                  >
                    ×
                  </button>
                )}
              </span>
            ))}
          </div>
          {canCull && onBatchUpdateMetadata && (
            <form
              className="keyword-add-form"
              onSubmit={(e) => {
                e.preventDefault();
                handleAddKeyword();
              }}
            >
              <input
                className="input keyword-add-input"
                placeholder="+ Add keyword..."
                value={newKeyword}
                onChange={(e) => setNewKeyword(e.target.value)}
              />
              <button type="submit" className="btn btn-sm" disabled={!newKeyword.trim()}>
                <Plus size={12} />
              </button>
            </form>
          )}
        </div>

        {exportsList.length > 0 && (
          <div className="inspector-section">
            <div className="inspector-label">Exports ({exportsList.length})</div>
            <div className="file-list">
              {exportsList.map((exp, idx) => {
                const isActive = viewMode === `export:${idx}`;
                return (
                  <div
                    key={exp.file.name}
                    className={`export-inspector-row ${isActive ? 'active' : ''}`}
                  >
                    <button
                      type="button"
                      className="export-inspector-preview-btn"
                      disabled={!exp.thumbnailUrl}
                      title={`Preview ${exp.variantLabel}`}
                      onClick={() => setViewMode(`export:${idx}`)}
                    >
                      <span className="export-inspector-label">{exp.variantLabel}</span>
                      <span className="export-inspector-path mono" title={exp.file.name}>
                        {exp.file.name}
                      </span>
                    </button>
                    <span className="mono" style={{ fontSize: 11, color: 'var(--text-muted)', flexShrink: 0 }}>
                      {formatBytes(exp.file.size)}
                    </span>
                    {exp.location !== 'cloud' && (
                      <button
                        type="button"
                        className="btn btn-ghost btn-sm"
                        style={{ padding: '2px 5px', height: 'auto' }}
                        title={`Reveal ${exp.file.name} in ${getFileManagerLabel()}`}
                        onClick={() => onRevealFileManager(photo, exp.file.name)}
                      >
                        <FolderOpen size={12} />
                      </button>
                    )}
                  </div>
                );
              })}
            </div>
          </div>
        )}

        <div className="inspector-section">
          <div className="inspector-label">Grouped Files on Disk ({attachedFiles.length})</div>
          <div className="file-list">
            {attachedFiles.map((f) => (
              <div key={f.name} className="file-row">
                <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                  {f.name}
                </span>
                <span style={{ color: 'var(--text-muted)', flexShrink: 0 }}>
                  {formatBytes(f.size)}
                </span>
              </div>
            ))}
          </div>
        </div>
      </aside>
    </div>
  );
}
