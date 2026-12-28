import { useEffect, useRef, useState } from 'react';
import {
  ChevronLeft,
  ChevronRight,
  ExternalLink,
  Flag,
  FolderOpen,
  Loader2,
  RotateCcw,
  X,
} from 'lucide-react';
import { EditorCliInfo, EditorKind, PhotoRatingPatch, PhotoUnit } from '@eridani/shared';
import { resolveMediaUrl } from '../api/client';
import { formatBytes, formatShortDate, getFileManagerLabel } from '../utils/format';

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
  editorCli?: EditorCliInfo;
  onChangeIndex: (next: number) => void;
  onClose: () => void;
  onOpenEditor: (photo: PhotoUnit) => void;
  onRevealFileManager: (photo: PhotoUnit) => void;
  onRatePhoto?: (photo: PhotoUnit, patch: PhotoRatingPatch) => void;
  onEditedPreviewCached?: (photoId: string) => void;
}

export function Lightbox({
  photos,
  index,
  editorCli,
  onChangeIndex,
  onClose,
  onOpenEditor,
  onRevealFileManager,
  onRatePhoto,
  onEditedPreviewCached,
}: LightboxProps) {
  const photo = photos[index];
  const editorName = editorCli?.editorName || 'Editor';
  const canRenderEdits = Boolean(editorCli?.available && editorCli?.supportsHeadlessRender);
  const canShowEdited = Boolean(
    photo?.hasEdits && canRenderEdits && photo?.editedThumbnailUrl,
  );
  const [viewMode, setViewMode] = useState<'edited' | 'original'>(
    canShowEdited ? 'edited' : 'original',
  );
  const [loadedEditedUrl, setLoadedEditedUrl] = useState<string | null>(null);
  const [renderState, setRenderState] = useState<'idle' | 'rendering' | 'ready' | 'error'>('idle');
  const [renderError, setRenderError] = useState<string | null>(null);
  const [retryNonce, setRetryNonce] = useState(0);
  const onEditedPreviewCachedRef = useRef(onEditedPreviewCached);
  onEditedPreviewCachedRef.current = onEditedPreviewCached;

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
  }, [photo?.id, canRenderEdits]);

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
    img.onload = () => {
      if (cancelled) return;
      setLoadedEditedUrl(editedPreviewUrl);
      setRenderState('ready');
      if (!photo.editedPreviewCached) {
        onEditedPreviewCachedRef.current?.(photo.id);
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
        onClose();
      } else if (e.key === 'ArrowLeft' && index > 0) {
        onChangeIndex(index - 1);
      } else if (e.key === 'ArrowRight' && index < photos.length - 1) {
        onChangeIndex(index + 1);
      } else if ((e.key === 'o' || e.key === 'O') && photo?.hasEdits) {
        e.preventDefault();
        setViewMode((curr) =>
          curr === 'edited' ? 'original' : canShowEdited ? 'edited' : 'original',
        );
      } else if (photo && onRatePhoto && photo.location !== 'cloud') {
        if (e.key >= '1' && e.key <= '5') {
          e.preventDefault();
          onRatePhoto(photo, { rating: Number(e.key) });
        } else if (e.key === '0') {
          e.preventDefault();
          onRatePhoto(photo, { rating: 0 });
        } else if (e.key === 'p' || e.key === 'P') {
          e.preventDefault();
          const nextFlag = photo.xmp?.pickFlag === 'pick' ? 'none' : 'pick';
          onRatePhoto(photo, { pickFlag: nextFlag });
        } else if (e.key === 'x' || e.key === 'X') {
          e.preventDefault();
          const nextFlag = photo.xmp?.pickFlag === 'reject' ? 'none' : 'reject';
          onRatePhoto(photo, { pickFlag: nextFlag });
        }
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [index, photos.length, photo, canShowEdited, onChangeIndex, onClose, onRatePhoto]);

  if (!photo) return null;

  const isDisplayingEdited =
    viewMode === 'edited' && Boolean(editedPreviewUrl) && loadedEditedUrl === editedPreviewUrl;
  const previewUrl = isDisplayingEdited ? editedPreviewUrl : originalPreviewUrl;
  const previewStatusText = !photo.hasEdits
    ? 'Original (unedited)'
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
    photo.editSidecarFile && photo.editSidecarFile.name !== photo.xmpFile?.name
      ? photo.editSidecarFile
      : undefined,
    photo.xmpFile,
  ].filter((f): f is NonNullable<typeof f> => Boolean(f));
  const currentRating = photo.xmp?.rating ?? 0;
  const currentFlag = photo.xmp?.pickFlag ?? 'none';
  const canCull = Boolean(onRatePhoto) && photo.location !== 'cloud';

  return (
    <div className="lightbox-backdrop" role="dialog" aria-modal="true" aria-label={photo.displayName}>
      <div className="lightbox-stage" onClick={onClose}>
        {index > 0 && (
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

        {previewUrl ? (
          <img
            src={previewUrl}
            alt={photo.displayName}
            onClick={(e) => e.stopPropagation()}
          />
        ) : (
          <div style={{ color: 'var(--text-secondary)' }}>Preview unavailable (cloud-only file)</div>
        )}

        {photo.hasEdits && (
          <div className="lightbox-mode-bar" onClick={(e) => e.stopPropagation()}>
            <div className="segmented" role="group" aria-label="Preview mode">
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
              <button
                type="button"
                className={viewMode === 'original' || !canShowEdited ? 'active' : ''}
                title="Show original unedited preview (key O)"
                onClick={() => setViewMode('original')}
              >
                Original
              </button>
            </div>
            <kbd className="keycap">O</kbd>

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
        )}

        {index < photos.length - 1 && (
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
                  onClick={() =>
                    onRatePhoto?.(photo, { rating: currentRating === n ? 0 : n })
                  }
                >
                  ★
                </button>
              ))}
              {currentRating > 0 && canCull && (
                <button
                  type="button"
                  className="cull-clear-btn"
                  title="Clear rating (key 0)"
                  onClick={() => onRatePhoto?.(photo, { rating: 0 })}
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
                  onRatePhoto?.(photo, { pickFlag: currentFlag === 'pick' ? 'none' : 'pick' })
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
                  onRatePhoto?.(photo, { pickFlag: currentFlag === 'reject' ? 'none' : 'reject' })
                }
              >
                Reject
                <kbd className="keycap">X</kbd>
              </button>
            </div>
            <div className="cull-hint">
              Shortcuts: <kbd className="keycap">1–5</kbd> rate · <kbd className="keycap">0</kbd> clear ·{' '}
              <kbd className="keycap">O</kbd> edit/orig · <kbd className="keycap">←/→</kbd> navigate
            </div>
          </div>
        </div>

        <div className="inspector-section">
          <div className="inspector-label">Exposure &amp; Capture</div>
          <div className="kv-row">
            <span className="kv-key">Captured</span>
            <span className="kv-val mono">{formatShortDate(photo.capturedAt)}</span>
          </div>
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
          {photo.xmp?.keywords && photo.xmp.keywords.length > 0 && (
            <div style={{ display: 'flex', flexWrap: 'wrap', gap: 5, marginTop: 4 }}>
              {photo.xmp.keywords.map((kw) => (
                <span key={kw} className="cat-tag">
                  {kw}
                </span>
              ))}
            </div>
          )}
        </div>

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
