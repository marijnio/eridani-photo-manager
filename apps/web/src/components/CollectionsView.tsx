import { useCallback, useEffect, useState } from 'react';
import {
  AlertTriangle,
  ArrowLeft,
  Bookmark,
  CheckSquare,
  Download,
  ExternalLink,
  Pencil,
  Plus,
  Square,
  Trash2,
  X,
} from 'lucide-react';
import {
  BatchMetadataPatch,
  CollectionDetail,
  CollectionSummary,
  ExportPhotoItem,
  PhotoRatingPatch,
  PhotoUnit,
} from '@eridani/shared';
import { api, resolveMediaUrl } from '../api/client';
import { formatShortDate } from '../utils/format';
import { Lightbox } from './Lightbox';
import { QuickExportModal } from './QuickExportModal';

interface CollectionsViewProps {
  collections: CollectionSummary[];
  localRoot?: string;
  onRefreshCollections: () => Promise<void>;
  onOpenAlbum: (albumId: string, photoId?: string) => void;
  onOpenEditor: (albumId: string, filename?: string) => void;
  onRevealFileManager: (albumId: string, filename?: string) => void;
  onRatePhoto: (albumId: string, photo: PhotoUnit, patch: PhotoRatingPatch) => void;
  onBatchUpdateMetadata?: (albumId: string, patch: BatchMetadataPatch) => Promise<void>;
  onNotify: (msg: string, kind?: 'success' | 'error') => void;
}

function itemKey(albumId: string, photoId: string): string {
  return `${albumId}::${photoId}`;
}

export function CollectionsView({
  collections,
  localRoot,
  onRefreshCollections,
  onOpenAlbum,
  onOpenEditor,
  onRevealFileManager,
  onRatePhoto,
  onBatchUpdateMetadata,
  onNotify,
}: CollectionsViewProps) {
  const [showCreateForm, setShowCreateForm] = useState(false);
  const [newName, setNewName] = useState('');
  const [newDescription, setNewDescription] = useState('');
  const [creating, setCreating] = useState(false);

  const [activeCollectionId, setActiveCollectionId] = useState<string | null>(null);
  const [detail, setDetail] = useState<CollectionDetail | null>(null);
  const [loadingDetail, setLoadingDetail] = useState(false);

  const [editingMeta, setEditingMeta] = useState(false);
  const [editName, setEditName] = useState('');
  const [editDescription, setEditDescription] = useState('');
  const [savingMeta, setSavingMeta] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [deleting, setDeleting] = useState(false);

  const [selectedKeys, setSelectedKeys] = useState<Set<string>>(new Set());
  const [lightboxIndex, setLightboxIndex] = useState<number | null>(null);
  const [exportItems, setExportItems] = useState<ExportPhotoItem[] | null>(null);

  const loadDetail = useCallback(
    async (id: string) => {
      setLoadingDetail(true);
      try {
        const res = await api.getCollection(id);
        setDetail(res);
        setEditName(res.name);
        setEditDescription(res.description);
      } catch (err) {
        onNotify(err instanceof Error ? err.message : 'Failed to load collection', 'error');
        setActiveCollectionId(null);
        setDetail(null);
      } finally {
        setLoadingDetail(false);
      }
    },
    [onNotify],
  );

  useEffect(() => {
    if (activeCollectionId) {
      void loadDetail(activeCollectionId);
    }
  }, [activeCollectionId, loadDetail]);

  const handleCreate = async () => {
    const trimmed = newName.trim();
    if (!trimmed || creating) return;
    setCreating(true);
    try {
      const created = await api.createCollection(trimmed, newDescription.trim() || undefined);
      setNewName('');
      setNewDescription('');
      setShowCreateForm(false);
      await onRefreshCollections();
      setActiveCollectionId(created.id);
      onNotify(`Created collection "${created.name}".`, 'success');
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to create collection', 'error');
    } finally {
      setCreating(false);
    }
  };

  const handleSaveMeta = async () => {
    if (!detail || !editName.trim() || savingMeta) return;
    setSavingMeta(true);
    try {
      await api.updateCollection(detail.id, {
        name: editName.trim(),
        description: editDescription.trim(),
      });
      setEditingMeta(false);
      await Promise.all([loadDetail(detail.id), onRefreshCollections()]);
      onNotify('Updated collection.', 'success');
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to update collection', 'error');
    } finally {
      setSavingMeta(false);
    }
  };

  const handleDeleteCollection = async () => {
    if (!detail || deleting) return;
    setDeleting(true);
    try {
      const name = detail.name;
      await api.deleteCollection(detail.id);
      setConfirmDelete(false);
      setActiveCollectionId(null);
      setDetail(null);
      setSelectedKeys(new Set());
      await onRefreshCollections();
      onNotify(`Deleted collection "${name}".`, 'success');
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to delete collection', 'error');
    } finally {
      setDeleting(false);
    }
  };

  const handlePruneMissing = async () => {
    if (!detail || detail.missingItems.length === 0) return;
    try {
      const res = await api.removeCollectionItems(detail.id, detail.missingItems);
      onNotify(`Removed ${res.removedCount} missing reference(s).`, 'success');
      await Promise.all([loadDetail(detail.id), onRefreshCollections()]);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to prune missing items', 'error');
    }
  };

  const handleRemoveSelected = async () => {
    if (!detail || selectedKeys.size === 0) return;
    const items = detail.photos
      .filter((p) => selectedKeys.has(itemKey(p.albumId, p.id)))
      .map((p) => ({ albumId: p.albumId, photoId: p.id }));
    if (items.length === 0) return;
    try {
      const res = await api.removeCollectionItems(detail.id, items);
      setSelectedKeys(new Set());
      onNotify(`Removed ${res.removedCount} photo(s) from collection.`, 'success');
      await Promise.all([loadDetail(detail.id), onRefreshCollections()]);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to remove photos', 'error');
    }
  };

  const toggleSelect = (p: PhotoUnit) => {
    const k = itemKey(p.albumId, p.id);
    setSelectedKeys((prev) => {
      const next = new Set(prev);
      if (next.has(k)) next.delete(k);
      else next.add(k);
      return next;
    });
  };

  const handleRateInCollection = (photo: PhotoUnit, patch: PhotoRatingPatch) => {
    onRatePhoto(photo.albumId, photo, patch);
    setDetail((curr) =>
      curr
        ? {
            ...curr,
            photos: curr.photos.map((p) =>
              p.albumId === photo.albumId && p.id === photo.id
                ? {
                    ...p,
                    xmp: {
                      ...(p.xmp ?? { keywords: [] }),
                      ...(patch.rating !== undefined ? { rating: patch.rating ?? undefined } : {}),
                      ...(patch.pickFlag !== undefined ? { pickFlag: patch.pickFlag } : {}),
                      ...(patch.label !== undefined
                        ? { label: patch.label === '' ? undefined : patch.label }
                        : {}),
                    },
                  }
                : p,
            ),
          }
        : curr,
    );
  };

  if (activeCollectionId) {
    if (loadingDetail && !detail) {
      return (
        <div className="empty-state">
          <h2>Loading collection...</h2>
          <p>Resolving photos from your archive folders.</p>
        </div>
      );
    }

    if (!detail) return null;

    const selectedPhotos = detail.photos.filter((p) => selectedKeys.has(itemKey(p.albumId, p.id)));

    return (
      <div>
        <div
          style={{
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'space-between',
            gap: 12,
            marginBottom: 16,
            flexWrap: 'wrap',
          }}
        >
          <div style={{ display: 'flex', alignItems: 'center', gap: 12 }}>
            <button
              type="button"
              className="btn btn-sm"
              onClick={() => {
                setActiveCollectionId(null);
                setDetail(null);
                setSelectedKeys(new Set());
                setConfirmDelete(false);
                setEditingMeta(false);
              }}
            >
              <ArrowLeft size={14} />
              Collections
            </button>
            <div>
              {editingMeta ? (
                <form
                  style={{ display: 'flex', flexDirection: 'column', gap: 6 }}
                  onSubmit={(e) => {
                    e.preventDefault();
                    void handleSaveMeta();
                  }}
                >
                  <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap', alignItems: 'center' }}>
                    <input
                      className="input"
                      style={{ fontSize: 15, padding: '4px 8px', width: 240 }}
                      value={editName}
                      autoFocus
                      onChange={(e) => setEditName(e.target.value)}
                    />
                    <input
                      className="input"
                      style={{ fontSize: 13, padding: '4px 8px', width: 240 }}
                      placeholder="Description (optional)"
                      value={editDescription}
                      onChange={(e) => setEditDescription(e.target.value)}
                    />
                    <button type="submit" className="btn btn-primary btn-sm" disabled={savingMeta}>
                      {savingMeta ? 'Saving…' : 'Save'}
                    </button>
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm"
                      onClick={() => setEditingMeta(false)}
                    >
                      Cancel
                    </button>
                  </div>
                </form>
              ) : (
                <>
                  <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                    <h2 style={{ margin: 0, fontSize: 18, letterSpacing: '-0.02em' }}>
                      {detail.name}
                    </h2>
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm"
                      title="Edit collection name & description"
                      onClick={() => {
                        setEditName(detail.name);
                        setEditDescription(detail.description);
                        setEditingMeta(true);
                      }}
                    >
                      <Pencil size={13} />
                    </button>
                  </div>
                  <div style={{ fontSize: 12, color: 'var(--text-muted)', marginTop: 2 }}>
                    {detail.photos.length} photo{detail.photos.length === 1 ? '' : 's'}
                    {detail.description ? ` · ${detail.description}` : ''}
                  </div>
                </>
              )}
            </div>
          </div>

          <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
            {detail.photos.length > 0 && (
              <button
                type="button"
                className="btn btn-primary btn-sm"
                onClick={() =>
                  setExportItems(
                    detail.photos.map((p) => ({ albumId: p.albumId, photoId: p.id })),
                  )
                }
              >
                <Download size={14} />
                Export All…
              </button>
            )}
            {confirmDelete ? (
              <>
                <button
                  type="button"
                  className="btn btn-danger btn-sm"
                  disabled={deleting}
                  onClick={() => void handleDeleteCollection()}
                >
                  <Trash2 size={13} />
                  {deleting ? 'Deleting…' : 'Confirm Delete'}
                </button>
                <button
                  type="button"
                  className="btn btn-ghost btn-sm"
                  disabled={deleting}
                  onClick={() => setConfirmDelete(false)}
                >
                  Cancel
                </button>
              </>
            ) : (
              <button
                type="button"
                className="btn btn-danger btn-sm"
                onClick={() => setConfirmDelete(true)}
              >
                <Trash2 size={13} />
                Delete
              </button>
            )}
          </div>
        </div>

        {detail.missingItems.length > 0 && (
          <div
            className="panel-card"
            style={{
              marginBottom: 14,
              flexDirection: 'row',
              alignItems: 'center',
              justifyContent: 'space-between',
              gap: 10,
              borderColor: 'rgba(235, 179, 68, 0.35)',
              flexWrap: 'wrap',
            }}
          >
            <div style={{ display: 'flex', alignItems: 'center', gap: 8, fontSize: 13 }}>
              <AlertTriangle size={16} style={{ color: 'var(--status-pending)', flexShrink: 0 }} />
              <span>
                {detail.missingItems.length} item{detail.missingItems.length === 1 ? '' : 's'} can
                no longer be found in local or cloud folders.
              </span>
            </div>
            <button type="button" className="btn btn-sm" onClick={() => void handlePruneMissing()}>
              Prune Missing
            </button>
          </div>
        )}

        {selectedKeys.size > 0 && (
          <div className="batch-bar" style={{ marginBottom: 14 }}>
            <div className="batch-bar-head">
              <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
                <strong>{selectedKeys.size} selected</strong>
                <button
                  type="button"
                  className="btn btn-ghost btn-sm"
                  onClick={() => setSelectedKeys(new Set())}
                >
                  <X size={12} /> Clear
                </button>
              </div>
              <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                <button
                  type="button"
                  className="btn btn-sm"
                  onClick={() =>
                    setExportItems(
                      selectedPhotos.map((p) => ({ albumId: p.albumId, photoId: p.id })),
                    )
                  }
                >
                  <Download size={13} />
                  Export Selected…
                </button>
                <button
                  type="button"
                  className="btn btn-danger btn-sm"
                  onClick={() => void handleRemoveSelected()}
                >
                  <Trash2 size={13} />
                  Remove from Collection
                </button>
              </div>
            </div>
          </div>
        )}

        {detail.photos.length === 0 ? (
          <div className="empty-state">
            <h2>This collection is empty</h2>
            <p>
              Select photos in any album and click <strong>+ Collection…</strong>, or add shots from
              the Lightbox inspector.
            </p>
          </div>
        ) : (
          <div
            style={{
              display: 'grid',
              gridTemplateColumns: 'repeat(auto-fill, minmax(210px, 1fr))',
              gap: 14,
            }}
          >
            {detail.photos.map((photo, idx) => {
              const k = itemKey(photo.albumId, photo.id);
              const selected = selectedKeys.has(k);
              const thumb = photo.thumbnailUrl
                ? resolveMediaUrl(`${photo.thumbnailUrl}?variant=grid`)
                : undefined;
              const albumTitle = photo.albumId.split('/').pop() || photo.albumId;
              const label = photo.xmp?.label;
              return (
                <div
                  key={k}
                  className={`photo-tile ${selected ? 'selected' : ''}`}
                  style={{ cursor: 'pointer' }}
                >
                  <div
                    className="photo-thumb-wrap"
                    onClick={() => setLightboxIndex(idx)}
                  >
                    {thumb ? (
                      <img src={thumb} alt={photo.displayName} loading="lazy" />
                    ) : (
                      <div className="album-cover-empty">No preview</div>
                    )}
                    <button
                      type="button"
                      className={`photo-select-check ${selected ? 'checked' : ''}`}
                      aria-label={selected ? 'Deselect photo' : 'Select photo'}
                      onClick={(e) => {
                        e.stopPropagation();
                        toggleSelect(photo);
                      }}
                    >
                      {selected ? <CheckSquare size={14} /> : <Square size={14} />}
                    </button>
                    {label && (
                      <span
                        className="color-label-dot"
                        style={{ background: label.toLowerCase() }}
                        title={`Label: ${label}`}
                      />
                    )}
                  </div>
                  <div className="photo-tile-meta">
                    <div style={{ minWidth: 0, flex: 1 }}>
                      <div className="photo-name mono" title={photo.displayName}>
                        {photo.displayName}
                      </div>
                      <button
                        type="button"
                        className="btn btn-ghost btn-sm"
                        style={{
                          padding: '1px 4px',
                          fontSize: 11,
                          height: 'auto',
                          color: 'var(--text-muted)',
                          maxWidth: '100%',
                          overflow: 'hidden',
                          textOverflow: 'ellipsis',
                          whiteSpace: 'nowrap',
                        }}
                        title={`Jump to album ${photo.albumId}`}
                        onClick={() => onOpenAlbum(photo.albumId, photo.id)}
                      >
                        <ExternalLink size={10} />
                        {albumTitle}
                      </button>
                    </div>
                    {photo.xmp?.rating ? (
                      <span style={{ fontSize: 11, color: '#f2c14e', flexShrink: 0 }}>
                        {'★'.repeat(photo.xmp.rating)}
                      </span>
                    ) : null}
                  </div>
                </div>
              );
            })}
          </div>
        )}

        {lightboxIndex !== null && detail.photos[lightboxIndex] && (
          <Lightbox
            photos={detail.photos}
            index={lightboxIndex}
            editorCli={detail.editorCli}
            onChangeIndex={setLightboxIndex}
            onClose={() => setLightboxIndex(null)}
            onOpenEditor={(p) =>
              onOpenEditor(
                p.albumId,
                p.rawFile?.name ?? p.jpegFile?.name ?? p.otherImageFile?.name,
              )
            }
            onRevealFileManager={(p, filename) =>
              onRevealFileManager(
                p.albumId,
                filename ?? p.rawFile?.name ?? p.jpegFile?.name ?? p.otherImageFile?.name,
              )
            }
            onRatePhoto={handleRateInCollection}
            onBatchUpdateMetadata={
              onBatchUpdateMetadata
                ? async (patch) => {
                    const active = detail.photos[lightboxIndex];
                    if (active) {
                      await onBatchUpdateMetadata(active.albumId, patch);
                      await loadDetail(detail.id);
                    }
                  }
                : undefined
            }
          />
        )}

        {exportItems && (
          <QuickExportModal
            items={exportItems}
            defaultFolderName={detail.name}
            localRoot={localRoot}
            editorName={detail.editorCli?.editorName}
            editorCliAvailable={detail.editorCli?.available}
            onClose={() => setExportItems(null)}
            onNotify={onNotify}
          />
        )}
      </div>
    );
  }

  return (
    <div>
      <div
        style={{
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'space-between',
          gap: 12,
          marginBottom: 18,
          flexWrap: 'wrap',
        }}
      >
        <div style={{ fontSize: 13, color: 'var(--text-secondary)' }}>
          Curate cross-album portfolios &amp; client sets. Stored portably in{' '}
          <span className="mono">.eridani/collections.json</span>.
        </div>
        <button
          id="btn-new-collection"
          type="button"
          className="btn btn-primary btn-sm"
          onClick={() => setShowCreateForm((v) => !v)}
        >
          <Plus size={14} />
          New Collection
        </button>
      </div>

      {showCreateForm && (
        <form
          className="panel-card"
          style={{ marginBottom: 18, gap: 10 }}
          onSubmit={(e) => {
            e.preventDefault();
            void handleCreate();
          }}
        >
          <div className="field-row">
            <div className="field">
              <label htmlFor="new-collection-name">Collection Name</label>
              <input
                id="new-collection-name"
                className="input"
                placeholder="e.g. 2026 Portfolio"
                autoFocus
                value={newName}
                onChange={(e) => setNewName(e.target.value)}
              />
            </div>
            <div className="field">
              <label htmlFor="new-collection-desc">Description (optional)</label>
              <input
                id="new-collection-desc"
                className="input"
                placeholder="e.g. Best shots for website & print"
                value={newDescription}
                onChange={(e) => setNewDescription(e.target.value)}
              />
            </div>
          </div>
          <div style={{ display: 'flex', gap: 8, justifyContent: 'flex-end' }}>
            <button
              type="button"
              className="btn btn-ghost btn-sm"
              onClick={() => setShowCreateForm(false)}
            >
              Cancel
            </button>
            <button
              type="submit"
              className="btn btn-primary btn-sm"
              disabled={!newName.trim() || creating}
            >
              {creating ? 'Creating…' : 'Create Collection'}
            </button>
          </div>
        </form>
      )}

      {collections.length === 0 ? (
        <div className="empty-state">
          <Bookmark size={32} style={{ color: 'var(--text-muted)', marginBottom: 8 }} />
          <h2>No collections yet</h2>
          <p>
            Create a portable cross-album collection to curate portfolios, print runs, or client
            deliverables without duplicating any files on disk.
          </p>
        </div>
      ) : (
        <div className="album-grid">
          {collections.map((col) => (
            <button
              key={col.id}
              type="button"
              className="album-card"
              onClick={() => setActiveCollectionId(col.id)}
              style={{ textAlign: 'left', padding: 0, cursor: 'pointer' }}
            >
              <div
                className="album-cover"
                style={{
                  display: 'grid',
                  gridTemplateColumns: col.coverThumbnails.length >= 2 ? '1fr 1fr' : '1fr',
                  gridTemplateRows: col.coverThumbnails.length >= 3 ? '1fr 1fr' : '1fr',
                  gap: 2,
                }}
              >
                {col.coverThumbnails.length === 0 ? (
                  <div className="album-cover-empty">
                    <Bookmark size={22} />
                  </div>
                ) : (
                  col.coverThumbnails.slice(0, 4).map((url, i) => (
                    <img
                      key={i}
                      src={resolveMediaUrl(`${url}?variant=grid`)}
                      alt=""
                      style={{ width: '100%', height: '100%', objectFit: 'cover' }}
                    />
                  ))
                )}
              </div>
              <div className="album-card-body">
                <div className="album-card-top">
                  <div className="album-title">{col.name}</div>
                  <span className="nav-count">{col.itemCount}</span>
                </div>
                {col.description && (
                  <div
                    style={{
                      fontSize: 12,
                      color: 'var(--text-secondary)',
                      overflow: 'hidden',
                      textOverflow: 'ellipsis',
                      whiteSpace: 'nowrap',
                    }}
                  >
                    {col.description}
                  </div>
                )}
                <div style={{ fontSize: 11, color: 'var(--text-muted)', marginTop: 4 }}>
                  Updated {formatShortDate(col.updatedAt)}
                </div>
              </div>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
