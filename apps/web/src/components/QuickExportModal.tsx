import { useEffect, useState } from 'react';
import { CheckCircle2, Download, FolderOpen, X } from 'lucide-react';
import {
  ExportPhotoItem,
  MetadataPolicy,
  QuickExportResult,
} from '@eridani/shared';
import { api } from '../api/client';
import { formatBytes } from '../utils/format';
import { FolderBrowserModal } from './FolderBrowserModal';

interface QuickExportModalProps {
  items: ExportPhotoItem[];
  singleAlbumId?: string;
  defaultFolderName?: string;
  localRoot?: string;
  editorName?: string;
  editorCliAvailable?: boolean;
  onClose: () => void;
  onExported?: (result: QuickExportResult) => void;
  onNotify: (msg: string, kind?: 'success' | 'error') => void;
}

interface ExportPreset {
  id: string;
  label: string;
  maxEdgePx: number;
  jpegQuality: number;
  metadataPolicy: MetadataPolicy;
}

const EXPORT_PRESETS: ExportPreset[] = [
  { id: 'web', label: 'Web (2048px · Q85 · Strip GPS)', maxEdgePx: 2048, jpegQuality: 85, metadataPolicy: 'strip_gps' },
  { id: 'social', label: 'Social (1600px · Q82 · Strip GPS)', maxEdgePx: 1600, jpegQuality: 82, metadataPolicy: 'strip_gps' },
  { id: 'client', label: 'Client Hi-Res (4000px · Q92 · Strip GPS)', maxEdgePx: 4000, jpegQuality: 92, metadataPolicy: 'strip_gps' },
  { id: 'full', label: 'Full Original (Full · Q95 · Keep EXIF)', maxEdgePx: 0, jpegQuality: 95, metadataPolicy: 'keep_all' },
];

export function QuickExportModal({
  items,
  singleAlbumId,
  defaultFolderName = 'QuickExport',
  localRoot,
  editorName = 'Editor',
  editorCliAvailable = false,
  onClose,
  onExported,
  onNotify,
}: QuickExportModalProps) {
  const safeFolder = defaultFolderName.replace(/[\\/]+/g, '-').trim() || 'QuickExport';
  const defaultDest = localRoot ? `${localRoot.replace(/[\\/]+$/, '')}/Exports/${safeFolder}` : '';

  const [destMode, setDestMode] = useState<'subfolder' | 'custom'>(
    singleAlbumId ? 'subfolder' : 'custom',
  );
  const [albumSubfolder, setAlbumSubfolder] = useState('Exports/Web');
  const [customDir, setCustomDir] = useState(defaultDest);
  const [maxEdgePx, setMaxEdgePx] = useState(2048);
  const [jpegQuality, setJpegQuality] = useState(85);
  const [metadataPolicy, setMetadataPolicy] = useState<MetadataPolicy>('strip_gps');
  const [filenamePrefix, setFilenamePrefix] = useState('');
  const [useEditorCli, setUseEditorCli] = useState(editorCliAvailable);
  const [preferExistingExport, setPreferExistingExport] = useState(true);
  const [browsing, setBrowsing] = useState(false);
  const [exporting, setExporting] = useState(false);
  const [result, setResult] = useState<QuickExportResult | null>(null);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !browsing && !exporting) onClose();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [browsing, exporting, onClose]);

  const applyPreset = (preset: ExportPreset) => {
    setMaxEdgePx(preset.maxEdgePx);
    setJpegQuality(preset.jpegQuality);
    setMetadataPolicy(preset.metadataPolicy);
  };

  const canSubmit =
    items.length > 0 &&
    !exporting &&
    (destMode === 'subfolder' ? Boolean(albumSubfolder.trim()) : Boolean(customDir.trim()));

  const handleExport = async () => {
    if (!canSubmit) return;
    setExporting(true);
    try {
      const res = await api.exportPhotos({
        items,
        ...(destMode === 'subfolder' && singleAlbumId
          ? { albumExportSubfolder: albumSubfolder.trim() }
          : { destinationDir: customDir.trim() }),
        maxEdgePx,
        jpegQuality,
        metadataPolicy,
        useEditorCli: editorCliAvailable && useEditorCli,
        preferExistingExport,
        filenamePrefix: filenamePrefix.trim(),
      });
      setResult(res);
      onExported?.(res);
      if (res.errors.length > 0) {
        onNotify(
          `Exported ${res.exportedCount} photo(s) with ${res.errors.length} error(s).`,
          'error',
        );
      } else {
        onNotify(
          `Exported ${res.exportedCount} photo(s) (${formatBytes(res.totalBytes)}).`,
          'success',
        );
      }
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Quick export failed', 'error');
    } finally {
      setExporting(false);
    }
  };

  return (
    <div
      className="folder-browser-backdrop"
      role="dialog"
      aria-modal="true"
      aria-label="Quick Export JPEGs"
    >
      <div className="folder-browser-modal quick-export-modal">
        <div className="folder-browser-header">
          <div>
            <h3>Quick Export ({items.length} photo{items.length === 1 ? '' : 's'})</h3>
            <p>Render resized JPEG deliverables with optional GPS/EXIF stripping.</p>
          </div>
          <button
            type="button"
            className="btn btn-ghost btn-sm"
            onClick={onClose}
            disabled={exporting}
            aria-label="Close"
          >
            <X size={16} />
          </button>
        </div>

        <div style={{ padding: '14px 18px', display: 'flex', flexDirection: 'column', gap: 14, overflowY: 'auto' }}>
          {result ? (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
              <div
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  gap: 10,
                  padding: 12,
                  borderRadius: 8,
                  background: 'rgba(69, 179, 127, 0.12)',
                  border: '1px solid rgba(69, 179, 127, 0.35)',
                }}
              >
                <CheckCircle2 size={18} style={{ color: 'var(--status-synced)', flexShrink: 0 }} />
                <div>
                  <div style={{ fontWeight: 600 }}>
                    Exported {result.exportedCount} JPEG{result.exportedCount === 1 ? '' : 's'} (
                    {formatBytes(result.totalBytes)})
                  </div>
                  <div className="mono" style={{ fontSize: 12, color: 'var(--text-secondary)', wordBreak: 'break-all' }}>
                    {result.destinationDir}
                  </div>
                </div>
              </div>
              {result.skippedCount > 0 && (
                <div style={{ fontSize: 12, color: 'var(--text-muted)' }}>
                  Skipped {result.skippedCount} item(s).
                </div>
              )}
              {result.warnings.length > 0 && (
                <div style={{ fontSize: 12, color: 'var(--status-pending)', display: 'flex', flexDirection: 'column', gap: 3 }}>
                  {result.warnings.map((w, i) => (
                    <div key={i}>• {w}</div>
                  ))}
                </div>
              )}
              {result.errors.length > 0 && (
                <div style={{ fontSize: 12, color: 'var(--status-danger)', display: 'flex', flexDirection: 'column', gap: 3 }}>
                  {result.errors.map((e, i) => (
                    <div key={i}>• {e}</div>
                  ))}
                </div>
              )}
              <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, marginTop: 4 }}>
                <button type="button" className="btn btn-primary btn-sm" onClick={onClose}>
                  Done
                </button>
              </div>
            </div>
          ) : (
            <>
              <div className="preset-chip-row">
                {EXPORT_PRESETS.map((preset) => {
                  const active =
                    maxEdgePx === preset.maxEdgePx &&
                    jpegQuality === preset.jpegQuality &&
                    metadataPolicy === preset.metadataPolicy;
                  return (
                    <button
                      key={preset.id}
                      type="button"
                      className={`btn btn-sm ${active ? 'btn-primary' : ''}`}
                      onClick={() => applyPreset(preset)}
                    >
                      {preset.label}
                    </button>
                  );
                })}
              </div>

              {singleAlbumId && (
                <div className="segmented" style={{ alignSelf: 'flex-start' }}>
                  <button
                    type="button"
                    className={destMode === 'subfolder' ? 'active' : ''}
                    onClick={() => setDestMode('subfolder')}
                  >
                    Album Export Subfolder
                  </button>
                  <button
                    type="button"
                    className={destMode === 'custom' ? 'active' : ''}
                    onClick={() => setDestMode('custom')}
                  >
                    Custom Folder
                  </button>
                </div>
              )}

              {destMode === 'subfolder' && singleAlbumId ? (
                <div className="field">
                  <label htmlFor="export-subfolder">Subfolder inside {singleAlbumId}</label>
                  <input
                    id="export-subfolder"
                    className="input mono"
                    placeholder="Exports/Web"
                    value={albumSubfolder}
                    onChange={(e) => setAlbumSubfolder(e.target.value)}
                  />
                  <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap', marginTop: 4 }}>
                    {['Exports/Web', 'Exports/Client', 'Exports/Print', 'Exports/Social'].map((sub) => (
                      <button
                        key={sub}
                        type="button"
                        className="btn btn-ghost btn-sm mono"
                        onClick={() => setAlbumSubfolder(sub)}
                      >
                        {sub}
                      </button>
                    ))}
                  </div>
                </div>
              ) : (
                <div className="field">
                  <label htmlFor="export-custom-dir">Destination Folder</label>
                  <div style={{ display: 'flex', gap: 8 }}>
                    <input
                      id="export-custom-dir"
                      className="input mono"
                      style={{ flex: 1 }}
                      placeholder="/path/to/export/folder"
                      value={customDir}
                      onChange={(e) => setCustomDir(e.target.value)}
                    />
                    <button
                      type="button"
                      className="btn btn-sm"
                      onClick={() => setBrowsing(true)}
                    >
                      <FolderOpen size={14} />
                      Browse…
                    </button>
                  </div>
                </div>
              )}

              <div className="field-row">
                <div className="field">
                  <label htmlFor="export-max-edge">Max Long Edge (px, 0 = Full size)</label>
                  <input
                    id="export-max-edge"
                    type="number"
                    min={0}
                    max={12000}
                    className="input mono"
                    value={maxEdgePx}
                    onChange={(e) => setMaxEdgePx(Math.max(0, Number(e.target.value) || 0))}
                  />
                </div>
                <div className="field">
                  <label htmlFor="export-quality">JPEG Quality (60–100)</label>
                  <input
                    id="export-quality"
                    type="number"
                    min={60}
                    max={100}
                    className="input mono"
                    value={jpegQuality}
                    onChange={(e) =>
                      setJpegQuality(Math.min(100, Math.max(60, Number(e.target.value) || 85)))
                    }
                  />
                </div>
              </div>

              <div className="field-row">
                <div className="field">
                  <label htmlFor="export-metadata-policy">Metadata &amp; Privacy</label>
                  <select
                    id="export-metadata-policy"
                    className="select"
                    value={metadataPolicy}
                    onChange={(e) => setMetadataPolicy(e.target.value as MetadataPolicy)}
                  >
                    <option value="keep_all">Keep all EXIF + ICC</option>
                    <option value="strip_gps">Strip GPS location (keep camera EXIF + ICC)</option>
                    <option value="strip_all">Strip all EXIF/XMP (keep ICC color profile)</option>
                  </select>
                </div>
                <div className="field">
                  <label htmlFor="export-prefix">Filename Prefix (optional)</label>
                  <input
                    id="export-prefix"
                    className="input mono"
                    placeholder="e.g. client_"
                    value={filenamePrefix}
                    onChange={(e) => setFilenamePrefix(e.target.value)}
                  />
                </div>
              </div>

              <div style={{ display: 'flex', flexDirection: 'column', gap: 6, fontSize: 13 }}>
                <label style={{ display: 'flex', alignItems: 'center', gap: 8, cursor: 'pointer' }}>
                  <input
                    type="checkbox"
                    checked={preferExistingExport}
                    onChange={(e) => setPreferExistingExport(e.target.checked)}
                  />
                  Prefer existing edited export file if available
                </label>
                {editorCliAvailable && (
                  <label style={{ display: 'flex', alignItems: 'center', gap: 8, cursor: 'pointer' }}>
                    <input
                      type="checkbox"
                      checked={useEditorCli}
                      onChange={(e) => setUseEditorCli(e.target.checked)}
                    />
                    Render edits with {editorName} CLI
                  </label>
                )}
              </div>

              <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, marginTop: 4 }}>
                <button
                  type="button"
                  className="btn btn-ghost btn-sm"
                  disabled={exporting}
                  onClick={onClose}
                >
                  Cancel
                </button>
                <button
                  id="btn-run-quick-export"
                  type="button"
                  className="btn btn-primary btn-sm"
                  disabled={!canSubmit}
                  onClick={() => void handleExport()}
                >
                  <Download size={14} />
                  {exporting
                    ? 'Exporting…'
                    : `Export ${items.length} JPEG${items.length === 1 ? '' : 's'}`}
                </button>
              </div>
            </>
          )}
        </div>
      </div>

      {browsing && (
        <FolderBrowserModal
          title="Select Export Folder"
          subtitle="Choose a destination folder for exported JPEG deliverables."
          initialPath={customDir || localRoot}
          onSelect={(chosen) => {
            setCustomDir(chosen);
            setBrowsing(false);
          }}
          onClose={() => setBrowsing(false)}
        />
      )}
    </div>
  );
}
