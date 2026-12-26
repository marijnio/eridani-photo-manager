import { useEffect } from 'react';
import { ChevronLeft, ChevronRight, ExternalLink, FolderOpen, X } from 'lucide-react';
import { PhotoUnit } from '@eridani/shared';
import { formatBytes, formatShortDate } from '../utils/format';

interface LightboxProps {
  photos: PhotoUnit[];
  index: number;
  onChangeIndex: (next: number) => void;
  onClose: () => void;
  onOpenRapidRaw: (photo: PhotoUnit) => void;
  onRevealFinder: (photo: PhotoUnit) => void;
}

export function Lightbox({
  photos,
  index,
  onChangeIndex,
  onClose,
  onOpenRapidRaw,
  onRevealFinder,
}: LightboxProps) {
  const photo = photos[index];

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose();
      else if (e.key === 'ArrowLeft' && index > 0) onChangeIndex(index - 1);
      else if (e.key === 'ArrowRight' && index < photos.length - 1) onChangeIndex(index + 1);
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [index, photos.length, onChangeIndex, onClose]);

  if (!photo) return null;

  const previewUrl = photo.thumbnailUrl ? `${photo.thumbnailUrl}?variant=preview` : undefined;
  const attachedFiles = [
    photo.rawFile,
    photo.jpegFile,
    photo.otherImageFile,
    photo.rrdataFile,
    photo.xmpFile,
  ].filter((f): f is NonNullable<typeof f> => Boolean(f));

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
          <div className="kv-row">
            <span className="kv-key">Rating</span>
            <span className="kv-val stars">
              {photo.xmp?.rating && photo.xmp.rating > 0
                ? '★'.repeat(photo.xmp.rating)
                : 'Unrated'}
            </span>
          </div>
          <div className="kv-row">
            <span className="kv-key">Flag</span>
            <span className="kv-val">
              {photo.xmp?.pickFlag === 'pick'
                ? 'Pick'
                : photo.xmp?.pickFlag === 'reject'
                  ? 'Rejected'
                  : 'None'}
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
