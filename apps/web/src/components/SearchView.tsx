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
  const [editedOnly, setEditedOnly] = useState(false);
  const [rawOnly, setRawOnly] = useState(false);
  const [videoOnly, setVideoOnly] = useState(false);
  const [camera, setCamera] = useState('');
  const [keyword, setKeyword] = useState('');

  const [results, setResults] = useState<SearchResponse | null>(null);
  const [loading, setLoading] = useState(false);
  const [rebuilding, setRebuilding] = useState(false);

  const runSearch = useCallback(async () => {
    setLoading(true);
    try {
      const q: SearchQuery = {
        q: queryText.trim() || undefined,
        rootId: rootId || undefined,
        year: year || undefined,
        minRating: minRating ? Number(minRating) : undefined,
        pickFlag: picksOnly ? 'pick' : undefined,
        hasEdits: editedOnly ? true : undefined,
        hasRaw: rawOnly ? true : undefined,
        hasVideo: videoOnly ? true : undefined,
        camera: camera || undefined,
        keyword: keyword || undefined,
        limit: 200,
      };
      const res = await api.searchLibrary(q);
      setResults(res);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Search failed', 'error');
    } finally {
      setLoading(false);
    }
  }, [queryText, rootId, year, minRating, picksOnly, editedOnly, rawOnly, videoOnly, camera, keyword, onNotify]);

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
    queryText.trim() || rootId || year || minRating || picksOnly || editedOnly || rawOnly || videoOnly || camera || keyword,
  );

  const clearFilters = () => {
    setQueryText('');
    setRootId('');
    setYear('');
    setMinRating('');
    setPicksOnly(false);
    setEditedOnly(false);
    setRawOnly(false);
    setVideoOnly(false);
    setCamera('');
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
              onClick={() => setPicksOnly((v) => !v)}
            >
              <Flag size={12} /> Picks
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
          {results.totalMatched > results.items.length ? ` (showing first ${results.items.length})` : ''}
        </div>
      )}

      {!loading && results && results.items.length === 0 ? (
        <div className="empty-state">
          <Search size={26} style={{ opacity: 0.45, marginBottom: 8 }} />
          <h2>No photos match your search</h2>
          <p>Try clearing a filter or click Rebuild Index if you recently moved files on disk.</p>
        </div>
      ) : (
        <div className="search-grid">
          {(results?.items ?? []).map((item) => {
            const thumb = resolveMediaUrl(item.thumbnailUrl);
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
      )}
    </div>
  );
}
