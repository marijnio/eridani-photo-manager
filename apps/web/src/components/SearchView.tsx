import { useCallback, useEffect, useState } from 'react';
import {
  Database,
  Film,
  Flag,
  HardDrive,
  RefreshCw,
  Search,
  X,
} from 'lucide-react';
import { LibraryRoot, SearchQuery, SearchResponse } from '@eridani/shared';
import { api, resolveMediaUrl } from '../api/client';
import { COLOR_LABELS } from '../utils/culling';
import { formatBytes } from '../utils/format';

interface SearchViewProps {
  roots: LibraryRoot[];
  onOpenPhoto: (albumId: string, photoId: string) => void;
  onNotify: (msg: string, kind?: 'success' | 'error') => void;
}

export function SearchView({ roots, onOpenPhoto, onNotify }: SearchViewProps) {
  const [queryText, setQueryText] = useState('');
  const [rootId, setRootId] = useState('');
  const [year, setYear] = useState('');
  const [minRating, setMinRating] = useState('');
  const [picksOnly, setPicksOnly] = useState(false);
  const [rejectedOnly, setRejectedOnly] = useState(false);
  const [editedOnly, setEditedOnly] = useState(false);
  const [rawOnly, setRawOnly] = useState(false);
  const [videoOnly, setVideoOnly] = useState(false);
  const [camera, setCamera] = useState('');
  const [lens, setLens] = useState('');
  const [label, setLabel] = useState('');
  const [keyword, setKeyword] = useState('');

  const [results, setResults] = useState<SearchResponse | null>(null);
  const [loading, setLoading] = useState(false);
  const [loadingMore, setLoadingMore] = useState(false);
  const [rebuilding, setRebuilding] = useState(false);

  const buildQuery = useCallback(
    (offset = 0): SearchQuery => ({
      q: queryText.trim() || undefined,
      rootId: rootId || undefined,
      year: year || undefined,
      minRating: minRating ? Number(minRating) : undefined,
      pickFlag: picksOnly ? 'pick' : rejectedOnly ? 'reject' : undefined,
      hasEdits: editedOnly ? true : undefined,
      hasRaw: rawOnly ? true : undefined,
      hasVideo: videoOnly ? true : undefined,
      camera: camera || undefined,
      lens: lens || undefined,
      label: label || undefined,
      keyword: keyword || undefined,
      limit: 200,
      offset,
    }),
    [
      queryText,
      rootId,
      year,
      minRating,
      picksOnly,
      rejectedOnly,
      editedOnly,
      rawOnly,
      videoOnly,
      camera,
      lens,
      label,
      keyword,
    ],
  );

  const runSearch = useCallback(async () => {
    setLoading(true);
    try {
      const res = await api.searchLibrary(buildQuery(0));
      setResults(res);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Search failed', 'error');
    } finally {
      setLoading(false);
    }
  }, [buildQuery, onNotify]);

  const loadMore = async () => {
    if (!results || loadingMore) return;
    setLoadingMore(true);
    try {
      const page = await api.searchLibrary(buildQuery(results.items.length));
      setResults((curr) =>
        curr
          ? {
              ...page,
              items: [...curr.items, ...page.items],
            }
          : page,
      );
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to load more results', 'error');
    } finally {
      setLoadingMore(false);
    }
  };

  useEffect(() => {
    const t = setTimeout(runSearch, 200);
    return () => clearTimeout(t);
  }, [runSearch]);

  const handleRebuild = async () => {
    setRebuilding(true);
    try {
      const stats = await api.rebuildSearchIndex();
      onNotify(
        `Indexed ${stats.indexedPhotos} photos across ${stats.indexedAlbums} albums in ${stats.durationMs}ms.`,
        'success',
      );
      await runSearch();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Index rebuild failed', 'error');
    } finally {
      setRebuilding(false);
    }
  };

  const hasFilters = Boolean(
    queryText.trim() ||
      rootId ||
      year ||
      minRating ||
      picksOnly ||
      rejectedOnly ||
      editedOnly ||
      rawOnly ||
      videoOnly ||
      camera ||
      lens ||
      label ||
      keyword,
  );

  const clearFilters = () => {
    setQueryText('');
    setRootId('');
    setYear('');
    setMinRating('');
    setPicksOnly(false);
    setRejectedOnly(false);
    setEditedOnly(false);
    setRawOnly(false);
    setVideoOnly(false);
    setCamera('');
    setLens('');
    setLabel('');
    setKeyword('');
  };

  return (
    <div>
      <div className="panel-card" style={{ marginBottom: 16, display: 'flex', flexDirection: 'column', gap: 12 }}>
        <div style={{ display: 'flex', gap: 10, alignItems: 'center', flexWrap: 'wrap' }}>
          <div className="search-box" style={{ flex: 1, minWidth: 240 }}>
            <Search size={15} />
            <input
              id="global-search-input"
              className="input"
              type="search"
              placeholder="Search filenames, albums, keywords, titles, captions, cameras..."
              value={queryText}
              onChange={(e) => setQueryText(e.target.value)}
            />
          </div>

          <span className="search-index-pill mono" title="Rebuildable cross-album search index in redb">
            <Database size={12} />
            {results ? `${results.indexedCount} indexed` : 'Indexing…'}
          </span>

          <button className="btn btn-sm" onClick={handleRebuild} disabled={rebuilding}>
            <RefreshCw size={13} className={rebuilding ? 'spin' : ''} />
            {rebuilding ? 'Rebuilding…' : 'Rebuild Index'}
          </button>
        </div>

        <div className="search-filter-row">
          <div className="search-toggle-pills">
            <button
              type="button"
              className={`filter-chip ${picksOnly ? 'active' : ''}`}
              onClick={() => {
                setPicksOnly((v) => !v);
                setRejectedOnly(false);
              }}
            >
              <Flag size={12} /> Picks
            </button>
            <button
              type="button"
              className={`filter-chip ${rejectedOnly ? 'active' : ''}`}
              onClick={() => {
                setRejectedOnly((v) => !v);
                setPicksOnly(false);
              }}
            >
              Rejected
            </button>
            <button
              type="button"
              className={`filter-chip ${editedOnly ? 'active' : ''}`}
              onClick={() => setEditedOnly((v) => !v)}
            >
              Edited
            </button>
            <button
              type="button"
              className={`filter-chip ${rawOnly ? 'active' : ''}`}
              onClick={() => setRawOnly((v) => !v)}
            >
              RAW
            </button>
            <button
              type="button"
              className={`filter-chip ${videoOnly ? 'active' : ''}`}
              onClick={() => setVideoOnly((v) => !v)}
            >
              <Film size={12} /> Video
            </button>
          </div>

          <div className="search-selects">
            <select
              className="input search-select"
              value={rootId}
              onChange={(e) => setRootId(e.target.value)}
              aria-label="Filter by root"
            >
              <option value="">All Roots</option>
              {roots.map((r) => (
                <option key={r.id} value={r.id}>{r.label}</option>
              ))}
            </select>

            <select
              className="input search-select"
              value={minRating}
              onChange={(e) => setMinRating(e.target.value)}
              aria-label="Minimum rating"
            >
              <option value="">Any Rating</option>
              <option value="1">1★+</option>
              <option value="2">2★+</option>
              <option value="3">3★+</option>
              <option value="4">4★+</option>
              <option value="5">5★ only</option>
            </select>

            <select
              className="input search-select"
              value={label}
              onChange={(e) => setLabel(e.target.value)}
              aria-label="Filter by color label"
            >
              <option value="">Any Color</option>
              {COLOR_LABELS.map((lbl) => (
                <option key={lbl} value={lbl}>{lbl}</option>
              ))}
            </select>

            {results && results.availableYears.length > 0 && (
              <select
                className="input search-select"
                value={year}
                onChange={(e) => setYear(e.target.value)}
                aria-label="Filter by year"
              >
                <option value="">Any Year</option>
                {results.availableYears.map((y) => (
                  <option key={y} value={y}>{y}</option>
                ))}
              </select>
            )}

            {results && results.availableCameras.length > 0 && (
              <select
                className="input search-select"
                value={camera}
                onChange={(e) => setCamera(e.target.value)}
                aria-label="Filter by camera"
              >
                <option value="">Any Camera</option>
                {results.availableCameras.map((c) => (
                  <option key={c} value={c}>{c}</option>
                ))}
              </select>
            )}

            {results && (results.availableLenses?.length ?? 0) > 0 && (
              <select
                className="input search-select"
                value={lens}
                onChange={(e) => setLens(e.target.value)}
                aria-label="Filter by lens"
              >
                <option value="">Any Lens</option>
                {results.availableLenses?.map((l) => (
                  <option key={l} value={l}>{l}</option>
                ))}
              </select>
            )}

            {results && results.availableKeywords.length > 0 && (
              <select
                className="input search-select"
                value={keyword}
                onChange={(e) => setKeyword(e.target.value)}
                aria-label="Filter by keyword"
              >
                <option value="">Any Keyword</option>
                {results.availableKeywords.map((kw) => (
                  <option key={kw} value={kw}>{kw}</option>
                ))}
              </select>
            )}

            {hasFilters && (
              <button type="button" className="btn btn-ghost btn-sm" onClick={clearFilters}>
                <X size={13} /> Clear
              </button>
            )}
          </div>
        </div>
      </div>

      {results && (
        <div style={{ fontSize: 12.5, color: 'var(--text-muted)', marginBottom: 12 }}>
          {loading ? 'Searching…' : `${results.totalMatched} photo${results.totalMatched === 1 ? '' : 's'} matched`}
          {results.totalMatched > results.items.length ? ` (showing ${results.items.length})` : ''}
        </div>
      )}

      {!loading && results && results.items.length === 0 ? (
        <div className="empty-state">
          <Search size={26} style={{ opacity: 0.45, marginBottom: 8 }} />
          <h2>No photos match your search</h2>
          <p>Try clearing a filter or click Rebuild Index if you recently moved files on disk.</p>
        </div>
      ) : (
        <>
          <div className="search-grid">
            {(results?.items ?? []).map((item) => {
              const thumb = resolveMediaUrl(item.thumbnailUrl);
              const colorLbl = item.label?.toLowerCase();
              return (
                <button
                  key={`${item.albumId}#${item.photoId}`}
                  type="button"
                  className="photo-tile search-result-tile"
                  onClick={() => onOpenPhoto(item.albumId, item.photoId)}
                >
                  <div className="photo-thumb-wrap">
                    {thumb ? (
                      <img src={thumb} alt={item.displayName} loading="lazy" />
                    ) : (
                      <div className="album-cover-empty">
                        <HardDrive size={18} />
                        <span>Cloud Only</span>
                      </div>
                    )}
                    <div className="photo-overlay-top">
                      {item.hasVideo && (
                        <span className="video-pill">
                          <Film size={10} /> Video
                        </span>
                      )}
                      {item.proxyCached && item.location === 'cloud' && (
                        <span className="proxy-pill">Proxy</span>
                      )}
                      {item.hasEdits && <span className="edited-pill">Edited</span>}
                    </div>
                  </div>
                  <div className="photo-tile-foot" style={{ textAlign: 'left', width: '100%' }}>
                    <div style={{ minWidth: 0, width: '100%' }}>
                      <div className="photo-name" title={item.displayName}>
                        {item.displayName}
                      </div>
                      <div style={{ fontSize: 11, color: 'var(--text-secondary)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                        {item.albumTitle}
                      </div>
                      <div className="photo-sub" style={{ marginTop: 2 }}>
                        {colorLbl && ['red', 'yellow', 'green', 'blue', 'purple'].includes(colorLbl) && (
                          <span className={`color-label-dot ${colorLbl}`} title={`Label: ${item.label}`} />
                        )}
                        <span className="mono">{formatBytes(item.totalBytes)}</span>
                        {item.rating && item.rating > 0 ? (
                          <span className="stars">{'★'.repeat(item.rating)}</span>
                        ) : null}
                        {item.pickFlag === 'pick' && (
                          <span style={{ color: 'var(--status-synced)' }}>Pick</span>
                        )}
                        {item.cameraModel && (
                          <span style={{ color: 'var(--text-muted)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                            {item.cameraModel}
                          </span>
                        )}
                      </div>
                      {item.keywords.length > 0 && (
                        <div className="keyword-row" style={{ marginTop: 4 }}>
                          {item.keywords.slice(0, 3).map((kw) => (
                            <span key={kw} className="keyword-chip" style={{ fontSize: 10, padding: '1px 5px' }}>
                              {kw}
                            </span>
                          ))}
                        </div>
                      )}
                    </div>
                  </div>
                </button>
              );
            })}
          </div>

          {results && results.items.length < results.totalMatched && (
            <div style={{ display: 'flex', justifyContent: 'center', marginTop: 18 }}>
              <button
                type="button"
                className="btn"
                disabled={loadingMore}
                onClick={loadMore}
              >
                {loadingMore
                  ? 'Loading…'
                  : `Load More (${results.totalMatched - results.items.length} remaining)`}
              </button>
            </div>
          )}
        </>
      )}
    </div>
  );
}
