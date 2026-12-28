import { useCallback, useEffect, useMemo, useState } from 'react';
import {
  AlertTriangle,
  ArrowLeft,
  ArrowRight,
  Ban,
  Check,
  CheckCircle2,
  Columns2,
  Copy,
  Eye,
  GitMerge,
  Layers,
  List,
  RefreshCw,
  ShieldCheck,
  Trash2,
  X,
} from 'lucide-react';
import {
  AlbumSyncComparison,
  FileSyncState,
  SyncCompareFileItem,
  SyncComparePhotoGroup,
  SyncConflictInspection,
  SyncFileDecision,
  SyncResolutionAction,
  XmpMetadata,
} from '@eridani/shared';
import { api, resolveMediaUrl } from '../api/client';
import { formatBytes, formatRelativeTimeDiff, formatTimestampShort } from '../utils/format';
import { SyncBadge } from './AlbumGrid';

interface SyncCompareModalProps {
  albumId: string;
  albumTitle?: string;
  cloudLabel: string;
  onClose: () => void;
  onResolved: () => Promise<void>;
  onNotify: (msg: string, kind?: 'success' | 'error') => void;
}

type FilterMode = 'changes' | 'conflicts' | 'deletions' | 'identical';
type ViewMode = 'grouped' | 'flat';

function fileStateLabel(state: FileSyncState, noBaseline: boolean): string {
  switch (state) {
    case 'identical':
      return 'Identical';
    case 'local_new':
      return 'New locally';
    case 'cloud_new':
      return 'New in cloud';
    case 'local_modified':
      return 'Edited locally';
    case 'cloud_modified':
      return 'Edited in cloud';
    case 'local_deleted':
      return 'Deleted locally';
    case 'cloud_deleted':
      return 'Deleted in cloud';
    case 'conflict_both_modified':
      return noBaseline ? 'Differs (no baseline)' : 'Both modified';
    case 'conflict_modify_delete':
      return 'Edited & deleted';
  }
}

function isDeletionState(state: FileSyncState): boolean {
  return (
    state === 'local_deleted' ||
    state === 'cloud_deleted' ||
    state === 'conflict_modify_delete'
  );
}

function isConflictState(state: FileSyncState): boolean {
  return state === 'conflict_both_modified' || state === 'conflict_modify_delete';
}

function formatJsonValue(v: unknown): string {
  if (v === null || v === undefined) return '—';
  if (typeof v === 'number') return Number.isInteger(v) ? String(v) : v.toFixed(2);
  if (typeof v === 'boolean') return v ? 'Yes' : 'No';
  if (typeof v === 'string') return v || '—';
  return JSON.stringify(v);
}

export function SyncCompareModal({
  albumId,
  albumTitle,
  cloudLabel,
  onClose,
  onResolved,
  onNotify,
}: SyncCompareModalProps) {
  const [comparison, setComparison] = useState<AlbumSyncComparison | null>(null);
  const [loading, setLoading] = useState(true);
  const [verifying, setVerifying] = useState(false);
  const [applying, setApplying] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const [viewMode, setViewMode] = useState<ViewMode>('grouped');
  const [filterMode, setFilterMode] = useState<FilterMode>('changes');

  const [decisions, setDecisions] = useState<Record<string, SyncResolutionAction>>({});
  const [mergedXmpMap, setMergedXmpMap] = useState<Record<string, XmpMetadata>>({});

  const [inspectedPhotoId, setInspectedPhotoId] = useState<string | null>(null);
  const [inspection, setInspection] = useState<SyncConflictInspection | null>(null);
  const [inspectLoading, setInspectLoading] = useState(false);
  const [visualMode, setVisualMode] = useState<'side_by_side' | 'flip'>('side_by_side');
  const [flipShowingCloud, setFlipShowingCloud] = useState(false);

  const initDecisionsFromComparison = useCallback((cmp: AlbumSyncComparison) => {
    const next: Record<string, SyncResolutionAction> = {};
    for (const f of cmp.files) {
      next[f.relativePath] = f.defaultAction;
    }
    setDecisions(next);
    setMergedXmpMap({});
  }, []);

  const loadComparison = useCallback(
    async (verifyChecksums = false) => {
      if (verifyChecksums) setVerifying(true);
      else setLoading(true);
      setError(null);
      try {
        const cmp = await api.compareAlbum(albumId, verifyChecksums);
        setComparison(cmp);
        initDecisionsFromComparison(cmp);
        if (verifyChecksums) {
          onNotify('Checksum verification complete.', 'success');
        }
      } catch (err) {
        const msg = err instanceof Error ? err.message : 'Failed to compare album';
        setError(msg);
      } finally {
        setLoading(false);
        setVerifying(false);
      }
    },
    [albumId, initDecisionsFromComparison, onNotify],
  );

  useEffect(() => {
    loadComparison(false);
  }, [loadComparison]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        onClose();
      } else if (e.code === 'Space' && inspectedPhotoId && visualMode === 'flip') {
        const target = e.target as HTMLElement | null;
        if (target && (target.tagName === 'INPUT' || target.tagName === 'BUTTON' || target.tagName === 'SELECT')) {
          return;
        }
        e.preventDefault();
        setFlipShowingCloud(true);
      }
    };
    const onKeyUp = (e: KeyboardEvent) => {
      if (e.code === 'Space' && visualMode === 'flip') {
        setFlipShowingCloud(false);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    window.addEventListener('keyup', onKeyUp);
    return () => {
      window.removeEventListener('keydown', onKeyDown);
      window.removeEventListener('keyup', onKeyUp);
    };
  }, [onClose, inspectedPhotoId, visualMode]);

  const handleInspectPhoto = async (photoId: string) => {
    if (inspectedPhotoId === photoId) {
      setInspectedPhotoId(null);
      setInspection(null);
      return;
    }
    setInspectedPhotoId(photoId);
    setInspectLoading(true);
    setFlipShowingCloud(false);
    try {
      const res = await api.inspectSyncConflict(albumId, photoId);
      setInspection(res);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Could not inspect photo diff', 'error');
    } finally {
      setInspectLoading(false);
    }
  };

  const setFileAction = (relPath: string, action: SyncResolutionAction, merged?: XmpMetadata) => {
    setDecisions((prev) => ({ ...prev, [relPath]: action }));
    if (merged) {
      setMergedXmpMap((prev) => ({ ...prev, [relPath]: merged }));
    }
  };

  const setGroupAction = (group: SyncComparePhotoGroup, action: SyncResolutionAction) => {
    setDecisions((prev) => {
      const next = { ...prev };
      for (const f of group.files) {
        if (f.state === 'identical') continue;
        if (action === 'push_to_cloud' && !f.local) {
          next[f.relativePath] = 'delete_cloud';
        } else if (action === 'pull_to_local' && !f.cloud) {
          next[f.relativePath] = 'delete_local';
        } else {
          next[f.relativePath] = action;
        }
      }
      return next;
    });
  };

  // Bulk presets
  const applyPreset = (
    preset: 'smart' | 'newer' | 'local' | 'cloud' | 'mirror_local' | 'mirror_cloud',
  ) => {
    if (!comparison) return;
    const next: Record<string, SyncResolutionAction> = {};
    for (const f of comparison.files) {
      if (f.state === 'identical') {
        next[f.relativePath] = 'noop';
        continue;
      }
      if (preset === 'smart') {
        next[f.relativePath] = f.defaultAction;
      } else if (preset === 'newer') {
        if (!f.requiresDecision) {
          next[f.relativePath] = f.defaultAction;
        } else if (f.local && f.cloud) {
          next[f.relativePath] = f.newerSide === 'cloud' ? 'pull_to_local' : 'push_to_cloud';
        } else if (f.local && !f.cloud) {
          next[f.relativePath] = 'push_to_cloud';
        } else {
          next[f.relativePath] = 'pull_to_local';
        }
      } else if (preset === 'local') {
        if (!f.requiresDecision) {
          next[f.relativePath] = f.defaultAction;
        } else {
          next[f.relativePath] = f.local ? 'push_to_cloud' : 'delete_cloud';
        }
      } else if (preset === 'cloud') {
        if (!f.requiresDecision) {
          next[f.relativePath] = f.defaultAction;
        } else {
          next[f.relativePath] = f.cloud ? 'pull_to_local' : 'delete_local';
        }
      } else if (preset === 'mirror_local') {
        next[f.relativePath] = f.local ? 'push_to_cloud' : 'delete_cloud';
      } else if (preset === 'mirror_cloud') {
        next[f.relativePath] = f.cloud ? 'pull_to_local' : 'delete_local';
      }
    }
    setDecisions(next);
  };

  const fileMatchesFilter = useCallback(
    (f: SyncCompareFileItem) => {
      if (filterMode === 'changes') return f.state !== 'identical';
      if (filterMode === 'conflicts') return isConflictState(f.state);
      if (filterMode === 'deletions') return isDeletionState(f.state);
      return f.state === 'identical';
    },
    [filterMode],
  );

  const visibleGroups = useMemo(() => {
    if (!comparison) return [];
    return comparison.groups
      .map((g) => ({
        ...g,
        files: g.files.filter(fileMatchesFilter),
      }))
      .filter((g) => g.files.length > 0);
  }, [comparison, fileMatchesFilter]);

  const visibleFiles = useMemo(() => {
    if (!comparison) return [];
    return comparison.files.filter(fileMatchesFilter);
  }, [comparison, fileMatchesFilter]);

  const tallies = useMemo(() => {
    let push = 0;
    let pull = 0;
    let keepBoth = 0;
    let merge = 0;
    let del = 0;
    let skip = 0;
    let unresolved = 0;
    let transferBytes = 0;
    if (!comparison) {
      return { push, pull, keepBoth, merge, del, skip, unresolved, transferBytes };
    }
    for (const f of comparison.files) {
      if (f.state === 'identical') continue;
      const act = decisions[f.relativePath] ?? f.defaultAction;
      if (act === 'push_to_cloud') {
        push++;
        transferBytes += f.local?.size ?? 0;
      } else if (act === 'pull_to_local') {
        pull++;
        transferBytes += f.cloud?.size ?? 0;
      } else if (act === 'keep_both') {
        keepBoth++;
        transferBytes += (f.local?.size ?? 0) + (f.cloud?.size ?? 0);
      } else if (act === 'merge_xmp') {
        merge++;
        transferBytes += f.local?.size ?? 0;
      } else if (act === 'delete_local' || act === 'delete_cloud') {
        del++;
      } else if (act === 'skip') {
        skip++;
      } else if (act === 'unresolved') {
        unresolved++;
      }
    }
    return { push, pull, keepBoth, merge, del, skip, unresolved, transferBytes };
  }, [comparison, decisions]);

  const handleApply = async () => {
    if (!comparison || tallies.unresolved > 0) return;
    const payloadDecisions: SyncFileDecision[] = comparison.files
      .filter((f) => f.state !== 'identical')
      .map((f) => {
        const action = decisions[f.relativePath] ?? f.defaultAction;
        return {
          relativePath: f.relativePath,
          action,
          ...(action === 'merge_xmp' && mergedXmpMap[f.relativePath]
            ? { mergedXmp: mergedXmpMap[f.relativePath] }
            : {}),
        };
      })
      .filter((d) => d.action !== 'noop' && d.action !== 'skip');

    if (payloadDecisions.length === 0) {
      onNotify('No file actions selected (all changes skipped).', 'success');
      onClose();
      return;
    }

    setApplying(true);
    try {
      const res = await api.resolveSync({
        albumId: comparison.albumId,
        decisions: payloadDecisions,
      });
      if (res.status === 'failed') {
        onNotify(res.message, 'error');
      } else {
        onNotify(res.message, 'success');
        await onResolved();
        if (tallies.skip === 0) {
          onClose();
        } else {
          await loadComparison(false);
        }
      }
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to apply sync plan', 'error');
    } finally {
      setApplying(false);
    }
  };

  const renderActionPicker = (item: SyncCompareFileItem) => {
    if (item.state === 'identical') {
      return <span className="compare-action-muted">In sync</span>;
    }
    const action = decisions[item.relativePath] ?? item.defaultAction;
    const isUnresolved = action === 'unresolved';

    return (
      <div className="compare-action-group">
        {item.local && (
          <button
            type="button"
            className={`compare-act-btn ${action === 'push_to_cloud' ? 'active-push' : ''}`}
            title={item.cloud ? `Overwrite ${cloudLabel} with local version` : `Copy local file to ${cloudLabel}`}
            onClick={() => setFileAction(item.relativePath, 'push_to_cloud')}
          >
            <ArrowRight size={12} />
            <span>{item.cloud ? 'Local → Cloud' : 'Restore Cloud'}</span>
          </button>
        )}
        {item.cloud && (
          <button
            type="button"
            className={`compare-act-btn ${action === 'pull_to_local' ? 'active-pull' : ''}`}
            title={item.local ? `Overwrite local with ${cloudLabel} version` : `Copy ${cloudLabel} file to local`}
            onClick={() => setFileAction(item.relativePath, 'pull_to_local')}
          >
            <ArrowLeft size={12} />
            <span>{item.local ? 'Cloud → Local' : 'Restore Local'}</span>
          </button>
        )}
        {item.local && item.cloud && (
          <button
            type="button"
            className={`compare-act-btn ${action === 'keep_both' ? 'active-both' : ''}`}
            title={`Save ${cloudLabel} version as a timestamped copy and keep both`}
            onClick={() => setFileAction(item.relativePath, 'keep_both')}
          >
            <Copy size={12} />
            <span>Keep Both</span>
          </button>
        )}
        {item.canMergeXmp && (
          <button
            type="button"
            className={`compare-act-btn ${action === 'merge_xmp' ? 'active-merge' : ''}`}
            title="Merge keywords and metadata from both XMP sidecars"
            onClick={() => setFileAction(item.relativePath, 'merge_xmp')}
          >
            <GitMerge size={12} />
            <span>Merge XMP</span>
          </button>
        )}
        {item.local && !item.cloud && isDeletionState(item.state) && (
          <button
            type="button"
            className={`compare-act-btn ${action === 'delete_local' ? 'active-del' : ''}`}
            title={`Delete local file (propagate ${cloudLabel} deletion)`}
            onClick={() => setFileAction(item.relativePath, 'delete_local')}
          >
            <Trash2 size={12} />
            <span>Del Local</span>
          </button>
        )}
        {!item.local && item.cloud && isDeletionState(item.state) && (
          <button
            type="button"
            className={`compare-act-btn ${action === 'delete_cloud' ? 'active-del' : ''}`}
            title={`Delete file from ${cloudLabel} (propagate local deletion)`}
            onClick={() => setFileAction(item.relativePath, 'delete_cloud')}
          >
            <Trash2 size={12} />
            <span>Del Cloud</span>
          </button>
        )}
        <button
          type="button"
          className={`compare-act-btn ${action === 'skip' ? 'active-skip' : ''}`}
          title="Leave unchanged for now"
          onClick={() => setFileAction(item.relativePath, 'skip')}
        >
          <Ban size={12} />
        </button>
        {isUnresolved && <span className="compare-unresolved-pill">Pick action</span>}
      </div>
    );
  };

  const renderFileRow = (item: SyncCompareFileItem, compact = false) => {
    const action = decisions[item.relativePath] ?? item.defaultAction;
    const isUnresolved = item.state !== 'identical' && action === 'unresolved';
    const relTime = formatRelativeTimeDiff(item.local?.mtimeMs, item.cloud?.mtimeMs);

    return (
      <div
        key={item.relativePath}
        className={`compare-file-row ${isUnresolved ? 'is-unresolved' : ''} ${
          isConflictState(item.state) ? 'is-conflict' : ''
        } ${compact ? 'is-compact' : ''}`}
      >
        <div className="compare-side-cell local">
          <div className="compare-file-name-row">
            <span className="compare-kind-pill">{item.fileKind.toUpperCase()}</span>
            <span className="mono compare-file-name" title={item.relativePath}>
              {item.relativePath}
            </span>
          </div>
          {item.local ? (
            <div className="mono compare-side-meta">
              <span>{formatBytes(item.local.size)}</span>
              <span>{formatTimestampShort(item.local.mtimeMs)}</span>
              {item.newerSide === 'local' && relTime && (
                <span className="compare-newer-tag local">{relTime}</span>
              )}
            </div>
          ) : (
            <div className="compare-missing-tag">
              {item.baseline ? 'Deleted locally' : 'Not in local'}
            </div>
          )}
        </div>

        <div className="compare-center-cell">
          <div className="compare-state-row">
            <span
              className={`compare-state-chip state-${item.state}`}
            >
              {fileStateLabel(item.state, item.noBaseline)}
            </span>
            {item.checksumVerified && (
              <span className="compare-csum-tag" title="Verified by checksum">
                <ShieldCheck size={11} />
              </span>
            )}
          </div>
          {renderActionPicker(item)}
        </div>

        <div className="compare-side-cell cloud">
          {item.cloud ? (
            <>
              <div className="compare-file-name-row cloud">
                <span className="mono compare-file-name" title={item.relativePath}>
                  {item.relativePath}
                </span>
                {viewMode === 'flat' && (
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm"
                    style={{ padding: '2px 6px', fontSize: 11 }}
                    onClick={() => handleInspectPhoto(item.photoId)}
                  >
                    <Eye size={12} />
                    Inspect
                  </button>
                )}
              </div>
              <div className="mono compare-side-meta cloud">
                {item.newerSide === 'cloud' && relTime && (
                  <span className="compare-newer-tag cloud">{relTime}</span>
                )}
                <span>{formatTimestampShort(item.cloud.mtimeMs)}</span>
                <span>{formatBytes(item.cloud.size)}</span>
              </div>
            </>
          ) : (
            <div className="compare-missing-tag cloud">
              {item.baseline ? 'Deleted in cloud' : 'Not in cloud'}
            </div>
          )}
        </div>
      </div>
    );
  };

  const renderInspectorPane = (photoId: string) => {
    if (inspectedPhotoId !== photoId) return null;

    if (inspectLoading) {
      return (
        <div className="compare-inspector">
          <div style={{ fontSize: 13, color: 'var(--text-secondary)' }}>
            Inspecting sidecar metadata and previews...
          </div>
        </div>
      );
    }
    if (!inspection) return null;

    const localImg = resolveMediaUrl(inspection.visual.localPreviewUrl);
    const cloudImg = resolveMediaUrl(inspection.visual.cloudPreviewUrl);
    const xmpDetails = inspection.files.filter((f) => f.xmpDiff);
    const sidecarDetails = inspection.files.filter((f) => f.sidecarDiff);

    return (
      <div className="compare-inspector">
        <div className="compare-inspector-head">
          <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
            <Eye size={14} color="var(--accent)" />
            <strong>Deep Diff Inspector — {photoId}</strong>
          </div>
          <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
            {localImg && cloudImg && (
              <div className="segmented">
                <button
                  className={visualMode === 'side_by_side' ? 'active' : ''}
                  onClick={() => setVisualMode('side_by_side')}
                >
                  <Columns2 size={12} /> Side-by-Side
                </button>
                <button
                  className={visualMode === 'flip' ? 'active' : ''}
                  onClick={() => {
                    setVisualMode('flip');
                    setFlipShowingCloud(false);
                  }}
                >
                  Flip (Hold Space)
                </button>
              </div>
            )}
            <button
              className="btn btn-ghost btn-sm"
              onClick={() => {
                setInspectedPhotoId(null);
                setInspection(null);
              }}
            >
              <X size={13} />
            </button>
          </div>
        </div>

        {inspection.visual.previewKind !== 'unavailable' && (localImg || cloudImg) && (
          <div className="compare-visual-wrap">
            {visualMode === 'side_by_side' ? (
              <div className="compare-visual-grid">
                <div className="compare-visual-card">
                  <div className="compare-visual-label">Local</div>
                  {localImg ? (
                    <img src={localImg} alt={`${photoId} local`} />
                  ) : (
                    <div className="compare-visual-empty">No local copy</div>
                  )}
                </div>
                <div className="compare-visual-card">
                  <div className="compare-visual-label">{cloudLabel}</div>
                  {cloudImg ? (
                    <img src={cloudImg} alt={`${photoId} ${cloudLabel}`} />
                  ) : (
                    <div className="compare-visual-empty">No cloud copy</div>
                  )}
                </div>
              </div>
            ) : (
              <div
                className="compare-visual-flip"
                onMouseDown={() => setFlipShowingCloud(true)}
                onMouseUp={() => setFlipShowingCloud(false)}
                onMouseLeave={() => setFlipShowingCloud(false)}
              >
                <div className="compare-visual-label">
                  {flipShowingCloud ? `${cloudLabel} (release to return)` : 'Local — hold Space or click to flip'}
                </div>
                <img
                  src={flipShowingCloud ? cloudImg : localImg}
                  alt={`${photoId} ${flipShowingCloud ? cloudLabel : 'local'}`}
                />
              </div>
            )}
            {inspection.visual.note && (
              <div className="compare-visual-note">{inspection.visual.note}</div>
            )}
          </div>
        )}

        {xmpDetails.map((d) => {
          const xd = d.xmpDiff!;
          return (
            <div key={d.relativePath} className="compare-diff-block">
              <div className="compare-diff-block-head">
                <span className="mono">{d.relativePath}</span>
                {xd.bytesIdentical ? (
                  <span className="badge badge-synced">Bytes identical</span>
                ) : (
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => {
                      setFileAction(d.relativePath, 'merge_xmp', xd.mergedPreview);
                      onNotify(`Selected merged XMP for ${d.relativePath}`, 'success');
                    }}
                  >
                    <GitMerge size={12} />
                    Use Merged XMP
                  </button>
                )}
              </div>
              {xd.fields.length === 0 ? (
                <div style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
                  No semantic metadata differences found between local and {cloudLabel} XMP files.
                </div>
              ) : (
                <table className="compare-diff-table">
                  <thead>
                    <tr>
                      <th>Field</th>
                      <th>Local</th>
                      <th>{cloudLabel}</th>
                      <th>Merged Result</th>
                    </tr>
                  </thead>
                  <tbody>
                    {xd.fields.map((f) => {
                      let mergedVal = '—';
                      if (f.field === 'rating') {
                        mergedVal = xd.mergedPreview.rating ? `${xd.mergedPreview.rating}★` : 'Unrated';
                      } else if (f.field === 'pickFlag') {
                        mergedVal = xd.mergedPreview.pickFlag ?? 'none';
                      } else if (f.field === 'label') {
                        mergedVal = xd.mergedPreview.label ?? '—';
                      } else if (f.field === 'keywords') {
                        mergedVal = xd.mergedPreview.keywords.join(', ') || '—';
                      } else if (f.field === 'title') {
                        mergedVal = xd.mergedPreview.title ?? '—';
                      } else if (f.field === 'caption') {
                        mergedVal = xd.mergedPreview.caption ?? '—';
                      }
                      return (
                        <tr key={f.field}>
                          <td className="field-col">{f.label}</td>
                          <td className="local-col">{f.localValue}</td>
                          <td className="cloud-col">{f.cloudValue}</td>
                          <td className="merged-col">{mergedVal}</td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
              )}
              {(xd.addedKeywordsLocal.length > 0 || xd.addedKeywordsCloud.length > 0) && (
                <div className="compare-kw-pills">
                  {xd.addedKeywordsLocal.map((kw) => (
                    <span key={`l-${kw}`} className="kw-pill local">
                      Local +{kw}
                    </span>
                  ))}
                  {xd.addedKeywordsCloud.map((kw) => (
                    <span key={`n-${kw}`} className="kw-pill cloud">
                      Cloud +{kw}
                    </span>
                  ))}
                </div>
              )}
            </div>
          );
        })}

        {sidecarDetails.map((d) => {
          const sd = d.sidecarDiff!;
          return (
            <div key={d.relativePath} className="compare-diff-block">
              <div className="compare-diff-block-head">
                <span className="mono">
                  {d.relativePath} ({sd.editorLabel} Adjustments)
                </span>
                {sd.bytesIdentical && (
                  <span className="badge badge-synced">Bytes identical</span>
                )}
              </div>
              {sd.diffs.length === 0 ? (
                <div style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
                  {sd.bytesIdentical
                    ? 'Edit files are byte-identical (only timestamps differed).'
                    : 'No adjustment differences parsed.'}
                </div>
              ) : (
                <table className="compare-diff-table">
                  <thead>
                    <tr>
                      <th>Adjustment</th>
                      <th>Local</th>
                      <th>{cloudLabel}</th>
                    </tr>
                  </thead>
                  <tbody>
                    {sd.diffs.map((row) => (
                      <tr key={row.path}>
                        <td className="field-col">{row.label}</td>
                        <td className="mono local-col">{formatJsonValue(row.localValue)}</td>
                        <td className="mono cloud-col">{formatJsonValue(row.cloudValue)}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
            </div>
          );
        })}

        {xmpDetails.length === 0 && sidecarDetails.length === 0 && (
          <div className="compare-diff-block">
            <div style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
              {inspection.files.some((f) => f.bytesIdentical === true)
                ? 'File contents are byte-identical despite differing timestamps.'
                : 'Use the visual previews and timestamps above to choose which version to keep.'}
            </div>
          </div>
        )}
      </div>
    );
  };

  const title = albumTitle || albumId.split('/').pop() || albumId;
  const totalChanges = comparison
    ? comparison.files.filter((f) => f.state !== 'identical').length
    : 0;
  const conflictCount = comparison
    ? comparison.files.filter((f) => isConflictState(f.state)).length
    : 0;
  const deletionCount = comparison
    ? comparison.files.filter((f) => isDeletionState(f.state)).length
    : 0;
  const identicalCount = comparison?.breakdown.identicalFiles ?? 0;

  return (
    <div
      className="compare-modal-backdrop"
      role="dialog"
      aria-modal="true"
      aria-label={`Compare and resolve ${title}`}
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="compare-modal">
        <header className="compare-header">
          <div style={{ minWidth: 0 }}>
            <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
              <h2 style={{ margin: 0, fontSize: 17, letterSpacing: '-0.02em' }}>
                Compare &amp; Resolve — {title}
              </h2>
              {comparison && <SyncBadge status={comparison.syncStatus} />}
              {comparison?.checksumsVerified && (
                <span className="badge badge-synced">
                  <ShieldCheck size={12} /> Checksums Verified
                </span>
              )}
            </div>
            <div className="mono" style={{ fontSize: 11.5, color: 'var(--text-muted)', marginTop: 3 }}>
              {albumId} ·{' '}
              {comparison?.baselineUpdatedAt
                ? `Baseline synced ${new Date(comparison.baselineUpdatedAt).toLocaleString('en-GB', {
                    month: 'short',
                    day: 'numeric',
                    hour: '2-digit',
                    minute: '2-digit',
                  })}`
                : 'No baseline yet — differing files require manual choice'}
            </div>
          </div>

          <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
            <button
              className="btn btn-sm"
              disabled={loading || verifying || applying}
              onClick={() => loadComparison(true)}
            >
              <RefreshCw size={13} className={verifying ? 'spin' : ''} />
              {verifying ? 'Verifying...' : 'Verify Checksums'}
            </button>
            <button className="btn btn-ghost btn-sm" onClick={onClose} aria-label="Close">
              <X size={16} />
            </button>
          </div>
        </header>

        <div className="compare-toolbar">
          <div className="segmented">
            <button
              className={filterMode === 'changes' ? 'active' : ''}
              onClick={() => setFilterMode('changes')}
            >
              Changes ({totalChanges})
            </button>
            <button
              className={filterMode === 'conflicts' ? 'active' : ''}
              onClick={() => setFilterMode('conflicts')}
            >
              Conflicts ({conflictCount})
            </button>
            <button
              className={filterMode === 'deletions' ? 'active' : ''}
              onClick={() => setFilterMode('deletions')}
            >
              Deletions ({deletionCount})
            </button>
            <button
              className={filterMode === 'identical' ? 'active' : ''}
              onClick={() => setFilterMode('identical')}
            >
              Identical ({identicalCount})
            </button>
          </div>

          <div className="segmented">
            <button
              className={viewMode === 'grouped' ? 'active' : ''}
              onClick={() => setViewMode('grouped')}
            >
              <Layers size={12} /> By Photo
            </button>
            <button
              className={viewMode === 'flat' ? 'active' : ''}
              onClick={() => setViewMode('flat')}
            >
              <List size={12} /> Flat Files
            </button>
          </div>
        </div>

        <div className="compare-presets">
          <span style={{ fontSize: 11.5, color: 'var(--text-muted)', marginRight: 4 }}>Presets:</span>
          <button className="btn btn-sm" onClick={() => applyPreset('smart')}>
            Two-Way Smart
          </button>
          <button className="btn btn-sm" onClick={() => applyPreset('newer')}>
            Conflicts → Keep Newer
          </button>
          <button className="btn btn-sm" onClick={() => applyPreset('local')}>
            Conflicts → Keep Local
          </button>
          <button className="btn btn-sm" onClick={() => applyPreset('cloud')}>
            Conflicts → Keep Cloud
          </button>
          <button className="btn btn-sm" onClick={() => applyPreset('mirror_local')}>
            Mirror Local → Cloud
          </button>
          <button className="btn btn-sm" onClick={() => applyPreset('mirror_cloud')}>
            Mirror Cloud → Local
          </button>
        </div>

        <div className="compare-col-headers">
          <span>Local</span>
          <span style={{ textAlign: 'center' }}>State &amp; Resolution Action</span>
          <span style={{ textAlign: 'right' }}>{cloudLabel}</span>
        </div>

        <div className="compare-body">
          {loading ? (
            <div className="compare-empty">Comparing local and {cloudLabel} files...</div>
          ) : error ? (
            <div className="compare-empty" style={{ color: 'var(--status-danger)' }}>
              {error}
            </div>
          ) : !comparison?.cloudReachable ? (
            <div className="compare-empty" style={{ color: 'var(--status-danger)' }}>
              {cloudLabel} is unreachable. Reconnect and try again.
            </div>
          ) : viewMode === 'grouped' ? (
            visibleGroups.length === 0 ? (
              <div className="compare-empty">
                <CheckCircle2 size={20} color="var(--status-synced)" />
                <span>No files match this filter.</span>
              </div>
            ) : (
              visibleGroups.map((group) => {
                const hasUnresolved = group.files.some(
                  (f) => f.state !== 'identical' && (decisions[f.relativePath] ?? f.defaultAction) === 'unresolved',
                );
                return (
                  <div
                    key={group.photoId}
                    className={`compare-group-card ${group.hasConflict ? 'has-conflict' : ''} ${
                      hasUnresolved ? 'has-unresolved' : ''
                    }`}
                  >
                    <div className="compare-group-head">
                      <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
                        {group.thumbnailUrl ? (
                          <img
                            src={resolveMediaUrl(group.thumbnailUrl)}
                            alt={group.displayName}
                            className="compare-group-thumb"
                          />
                        ) : (
                          <div className="compare-group-thumb placeholder" />
                        )}
                        <div>
                          <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                            <strong className="mono" style={{ fontSize: 13.5 }}>
                              {group.displayName}
                            </strong>
                            {group.hasConflict && (
                              <span className="badge badge-conflict">
                                <AlertTriangle size={11} /> Conflict
                              </span>
                            )}
                          </div>
                          <div style={{ fontSize: 11.5, color: 'var(--text-muted)' }}>
                            {group.files.length} file{group.files.length === 1 ? '' : 's'}
                          </div>
                        </div>
                      </div>

                      <div style={{ display: 'flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
                        <button
                          type="button"
                          className="btn btn-sm"
                          onClick={() => handleInspectPhoto(group.photoId)}
                        >
                          <Eye size={12} />
                          {inspectedPhotoId === group.photoId ? 'Hide Diff' : 'Inspect'}
                        </button>
                        {group.files.some((f) => f.state !== 'identical') && (
                          <>
                            <button
                              type="button"
                              className="btn btn-sm"
                              onClick={() => setGroupAction(group, 'push_to_cloud')}
                            >
                              All Local → Cloud
                            </button>
                            <button
                              type="button"
                              className="btn btn-sm"
                              onClick={() => setGroupAction(group, 'pull_to_local')}
                            >
                              All Cloud → Local
                            </button>
                          </>
                        )}
                      </div>
                    </div>

                    {group.files.map((f) => renderFileRow(f, true))}
                    {renderInspectorPane(group.photoId)}
                  </div>
                );
              })
            )
          ) : visibleFiles.length === 0 ? (
            <div className="compare-empty">
              <CheckCircle2 size={20} color="var(--status-synced)" />
              <span>No files match this filter.</span>
            </div>
          ) : (
            <>
              {visibleFiles.map((f) => renderFileRow(f, false))}
              {inspectedPhotoId && renderInspectorPane(inspectedPhotoId)}
            </>
          )}
        </div>

        <footer className="compare-footer">
          <div className="compare-tally mono">
            {tallies.push > 0 && <span className="tally-chip push">↑ {tallies.push} Push</span>}
            {tallies.pull > 0 && <span className="tally-chip pull">↓ {tallies.pull} Pull</span>}
            {tallies.keepBoth > 0 && (
              <span className="tally-chip both">⊕ {tallies.keepBoth} Keep Both</span>
            )}
            {tallies.merge > 0 && (
              <span className="tally-chip merge">⇄ {tallies.merge} Merge XMP</span>
            )}
            {tallies.del > 0 && <span className="tally-chip del">✕ {tallies.del} Delete</span>}
            {tallies.skip > 0 && <span className="tally-chip skip">⊘ {tallies.skip} Skip</span>}
            {tallies.transferBytes > 0 && (
              <span style={{ color: 'var(--text-muted)' }}>
                ~{formatBytes(tallies.transferBytes)}
              </span>
            )}
          </div>

          <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
            <button className="btn" onClick={onClose} disabled={applying}>
              Cancel
            </button>
            <button
              className="btn btn-primary"
              disabled={loading || applying || tallies.unresolved > 0 || totalChanges === 0}
              onClick={handleApply}
            >
              {tallies.unresolved > 0 ? (
                <>
                  <AlertTriangle size={14} />
                  Resolve {tallies.unresolved} conflict{tallies.unresolved === 1 ? '' : 's'} to apply
                </>
              ) : applying ? (
                <>
                  <RefreshCw size={14} className="spin" />
                  Applying...
                </>
              ) : (
                <>
                  <Check size={14} />
                  Apply Sync Plan
                </>
              )}
            </button>
          </div>
        </footer>
      </div>
    </div>
  );
}
