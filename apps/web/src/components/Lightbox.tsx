import { useEffect } from 'react';
import { ChevronLeft, ChevronRight, ExternalLink, Flag, FolderOpen, X } from 'lucide-react';
import { PhotoRatingPatch, PhotoUnit } from '@eridani/shared';
import { resolveMediaUrl } from '../api/client';
import { formatBytes, formatShortDate } from '../utils/format';

interface LightboxProps {
  photos: PhotoUnit[];
  index: number;
  onChangeIndex: (next: number) => void;
  onClose: () => void;
  onOpenRapidRaw: (photo: PhotoUnit) => void;
  onRevealFinder: (photo: PhotoUnit) => void;
  onRatePhoto?: (photo: PhotoUnit, patch: PhotoRatingPatch) => void;
}

export function Lightbox({
  photos,
  index,
  onChangeIndex,
  onClose,
  onOpenRapidRaw,
  onRevealFinder,
  onRatePhoto,
}: LightboxProps) {
  const photo = photos[index];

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
      } else if (photo && onRatePhoto && photo.location !== 'nas') {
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
  }, [index, photos.length, photo, onChangeIndex, onClose, onRatePhoto]);

  if (!photo) return null;

  const previewUrl = photo.thumbnailUrl
    ? resolveMediaUrl(`${photo.thumbnailUrl}?variant=preview`)
    : undefined;
  const attachedFiles = [
    photo.rawFile,
    photo.jpegFile,
    photo.otherImageFile,
    photo.rrdataFile,
    photo.xmpFile,
  ].filter((f): f is NonNullable<typeof f> => Boolean(f));
  const currentRating = photo.xmp?.rating ?? 0;
  const currentFlag = photo.xmp?.pickFlag ?? 'none';
  const canCull = Boolean(onRatePhoto) && photo.location !== 'nas';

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
          <div style={{ color: 'var(--text-secondary)' }}>Preview unavailable (NAS-only file)</div>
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
            onClick={() => onOpenRapidRaw(photo)}
            disabled={photo.location === 'nas'}
          >
            <ExternalLink size={14} />
            Open in RapidRAW
          </button>
          <button
            className="btn"
            onClick={() => onRevealFinder(photo)}
            disabled={photo.location === 'nas'}
          >
            <FolderOpen size={14} />
            Reveal in Finder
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
              <kbd className="keycap">←/→</kbd> navigate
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
                ? 'Mac + NAS'
                : photo.location === 'local'
                  ? 'Mac only'
                  : 'NAS only'}
            </span>
          </div>
        </div>

        <div className="inspector-section">
          <div className="inspector-label">RapidRAW &amp; XMP Sidecar</div>
          <div className="kv-row">
            <span className="kv-key">RapidRAW Edit</span>
            <span className="kv-val" style={{ color: photo.hasRapidRawEdits ? 'var(--accent)' : undefined }}>
              {photo.hasRapidRawEdits ? 'Edited (.rrdata)' : 'Unedited'}
            </span>
          </div>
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
