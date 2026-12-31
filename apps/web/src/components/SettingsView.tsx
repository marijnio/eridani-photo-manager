import { useEffect, useState } from 'react';
import {
  CheckCircle2,
  ExternalLink,
  FolderOpen,
  Plug,
  Plus,
  Save,
  Search,
  Sparkles,
  Trash2,
  XCircle,
} from 'lucide-react';
import {
  AppConfig,
  AutoWarmEditsMode,
  CloudConnectionStatus,
  DetectedEditor,
  EditorConfig,
  EditorKind,
  FolderRulesConfig,
  IngestMetadataPreset,
  LibraryRoot,
  MetadataPolicy,
  PublishProfile,
  PublishSelectionMode,
  PublishSourceMode,
  PublishTargetKind,
  PublishTargetTestResult,
  SandboxStatus,
  SidecarSyncMode,
} from '@eridani/shared';
import { api } from '../api/client';
import { isDesktopApp, pickNativeDirectory, pickNativeFile } from '../api/desktop';
import { docsUrl } from '../utils/docs';

function DocGuideLink({ path, label = 'Guide' }: { path: string; label?: string }) {
  return (
    <a
      className="doc-help-link"
      href={docsUrl(path)}
      target="_blank"
      rel="noopener noreferrer"
    >
      <span>{label}</span>
      <ExternalLink size={11} />
    </a>
  );
}

const EDITOR_PRESETS: Record<EditorKind, { name: string; exts: string[] }> = {
  rapid_raw: { name: 'RapidRAW', exts: ['rrdata'] },
  darktable: { name: 'Darktable', exts: ['xmp'] },
  raw_therapee: { name: 'RawTherapee', exts: ['pp3'] },
  art: { name: 'ART', exts: ['arp'] },
  generic: { name: 'External Editor', exts: ['xmp', 'dop', 'cos'] },
  custom: { name: 'Custom Editor', exts: [] },
};

const ROOT_ICONS = ['camera', 'folder', 'briefcase', 'user', 'film', 'star', 'globe'];

const INGEST_TEMPLATES = [
  '{year}/{dateCompact} {title}',
  '{year}/{date} {title}',
  '{year}/{month}/{date} {title}',
  '{year}/{month}/{day}',
  '{dateCompact} {title}',
  '{year}/{title}',
];

const DEFAULT_FOLDER_RULES: FolderRulesConfig = {
  sourceSubfolders: ['Raw', 'RAWs', 'Originals', 'Masters', 'DNG', 'JPG', 'JPEG', 'SOOC'],
  exportSubfolders: [
    'Exports',
    'Export',
    'Edits',
    'Edited',
    'Final',
    'Finals',
    'Output',
    'Web',
    'Print',
    'Social',
    'Selects',
    'darktable_exported',
  ],
  ignoredSubfolders: ['CaptureOne', '.dtrash', 'Lightroom', 'Proxies', 'Cache', 'Trash', 'Rejects'],
  excludeExportsFromCloudSync: false,
};

function parseCsvList(raw: string): string[] {
  return raw
    .split(',')
    .map((s) => s.trim())
    .filter(Boolean);
}

function slugifyRootId(raw: string): string {
  const s = raw
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '');
  return s || 'root';
}

function ScopePill({ scope }: { scope: 'archive' | 'device' }) {
  return (
    <span className={`scope-pill ${scope === 'archive' ? 'scope-pill-archive' : 'scope-pill-device'}`}>
      {scope === 'archive' ? 'Saved in Archive' : 'This Device Only'}
    </span>
  );
}

interface SettingsViewProps {
  config: AppConfig | null;
  sandbox: SandboxStatus | null;
  onConfigSaved: (next: AppConfig) => void;
  onOpenArchiveLauncher: () => void;
  onLaunchSandbox: () => Promise<void>;
  launchingSandbox: boolean;
  onNotify: (msg: string, kind?: 'success' | 'error') => void;
}

export function SettingsView({
  config,
  sandbox,
  onConfigSaved,
  onOpenArchiveLauncher,
  onLaunchSandbox,
  launchingSandbox,
  onNotify,
}: SettingsViewProps) {
  const [form, setForm] = useState<AppConfig | null>(config);
  const [extraPathsText, setExtraPathsText] = useState('');
  const [sidecarExtsText, setSidecarExtsText] = useState('');
  const [sourceSubfoldersText, setSourceSubfoldersText] = useState('');
  const [exportSubfoldersText, setExportSubfoldersText] = useState('');
  const [ignoredSubfoldersText, setIgnoredSubfoldersText] = useState('');
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<CloudConnectionStatus | null>(null);
  const [detecting, setDetecting] = useState(false);
  const [detectedEditors, setDetectedEditors] = useState<DetectedEditor[] | null>(null);
  const [detectingRclone, setDetectingRclone] = useState(false);
  const [rcloneRemotes, setRcloneRemotes] = useState<string[] | null>(null);
  const [testingProfileId, setTestingProfileId] = useState<string | null>(null);
  const [profileTestResults, setProfileTestResults] = useState<
    Record<string, PublishTargetTestResult>
  >({});

  useEffect(() => {
    if (config) {
      setForm(config);
      setExtraPathsText(config.extraDevicePaths.join('\n'));
      setSidecarExtsText(config.editor.sidecarExtensions.join(', '));
      const fr = config.folderRules ?? DEFAULT_FOLDER_RULES;
      setSourceSubfoldersText(fr.sourceSubfolders.join(', '));
      setExportSubfoldersText(fr.exportSubfolders.join(', '));
      setIgnoredSubfoldersText(fr.ignoredSubfolders.join(', '));
    }
  }, [config]);

  if (!form) return null;

  const isSingleRoot = form.roots.length === 1 && form.roots[0].path.trim() === '';

  const handleSave = async () => {
    setSaving(true);
    try {
      const extraDevicePaths = extraPathsText
        .split('\n')
        .map((s) => s.trim())
        .filter(Boolean);
      const sidecarExtensions = sidecarExtsText
        .split(',')
        .map((s) => s.trim().replace(/^\./, '').toLowerCase())
        .filter(Boolean);
      const folderRules: FolderRulesConfig = {
        sourceSubfolders: parseCsvList(sourceSubfoldersText),
        exportSubfolders: parseCsvList(exportSubfoldersText),
        ignoredSubfolders: parseCsvList(ignoredSubfoldersText),
        excludeExportsFromCloudSync: Boolean(form.folderRules?.excludeExportsFromCloudSync),
      };
      const { config: saved } = await api.updateConfig({
        ...form,
        editor: {
          ...form.editor,
          sidecarExtensions,
        },
        folderRules,
        extraDevicePaths,
      });
      onConfigSaved(saved);
      onNotify('Configuration saved.', 'success');
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to save config', 'error');
    } finally {
      setSaving(false);
    }
  };

  const handleDetectEditors = async () => {
    setDetecting(true);
    try {
      const { editors } = await api.detectEditors();
      setDetectedEditors(editors);
      if (editors.length === 0) {
        onNotify('No supported editors auto-detected on standard paths.', 'error');
      } else {
        onNotify(`Detected ${editors.length} installed editor(s).`, 'success');
      }
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Editor detection failed', 'error');
    } finally {
      setDetecting(false);
    }
  };

  const applyEditorPreset = (kind: EditorKind) => {
    const preset = EDITOR_PRESETS[kind];
    setForm({
      ...form,
      editor: {
        ...form.editor,
        kind,
        name: preset.name,
        sidecarExtensions: preset.exts,
      },
    });
    setSidecarExtsText(preset.exts.join(', '));
  };

  const applyDetectedEditor = (det: DetectedEditor) => {
    const exts = EDITOR_PRESETS[det.kind].exts;
    const next: EditorConfig = {
      kind: det.kind,
      name: det.name,
      appPath: det.appPath,
      cliPath: det.cliPath,
      sidecarExtensions: exts,
    };
    setForm({ ...form, editor: next });
    setSidecarExtsText(exts.join(', '));
    onNotify(`Selected ${det.name}. Save Settings to apply.`, 'success');
  };

  const toggleSingleRootMode = (enableSingle: boolean) => {
    if (enableSingle) {
      setForm({
        ...form,
        roots: [
          {
            id: 'default',
            path: '',
            label: 'Archive',
            icon: 'camera',
            publishByDefault: true,
          },
        ],
      });
    } else {
      setForm({
        ...form,
        roots: [
          {
            id: 'library',
            path: 'Library',
            label: 'Library',
            icon: 'camera',
            publishByDefault: true,
          },
          {
            id: 'private',
            path: 'Private',
            label: 'Private',
            icon: 'briefcase',
            publishByDefault: false,
          },
        ],
      });
    }
  };

  const updateRoot = (idx: number, patch: Partial<LibraryRoot>) => {
    const next = form.roots.map((r, i) => (i === idx ? { ...r, ...patch } : r));
    setForm({ ...form, roots: next });
  };

  const addRoot = () => {
    const n = form.roots.length + 1;
    const baseName = `Root${n}`;
    let id = slugifyRootId(baseName);
    while (form.roots.some((r) => r.id === id)) {
      id = `${id}-${Math.floor(Math.random() * 90 + 10)}`;
    }
    setForm({
      ...form,
      roots: [
        ...form.roots,
        {
          id,
          path: baseName,
          label: `Root ${n}`,
          icon: 'folder',
          publishByDefault: true,
        },
      ],
    });
  };

  const removeRoot = (idx: number) => {
    if (form.roots.length <= 1) return;
    setForm({
      ...form,
      roots: form.roots.filter((_, i) => i !== idx),
    });
  };

  const handleTestCloud = async () => {
    setTesting(true);
    try {
      // Save current fields first so the test checks what the user entered
      await handleSave();
      const res = await api.testCloud();
      setTestResult(res);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Cloud connection test failed', 'error');
    } finally {
      setTesting(false);
    }
  };

  const applyCloudPreset = (
    preset: 'cloud_folder' | 'external_drive' | 'remote_ssh' | 'rclone',
  ) => {
    if (preset === 'cloud_folder') {
      setForm({ ...form, cloudMode: 'local', cloudLabel: 'Cloud Storage' });
    } else if (preset === 'external_drive') {
      setForm({ ...form, cloudMode: 'local', cloudLabel: 'External Drive' });
    } else if (preset === 'rclone') {
      setForm({
        ...form,
        cloudMode: 'rclone',
        cloudLabel: 'rclone Cloud',
        sandboxActive: false,
      });
    } else {
      setForm({
        ...form,
        cloudMode: 'ssh',
        cloudLabel: 'Private Cloud',
        sandboxActive: false,
      });
    }
  };

  const handleDetectRcloneRemotes = async () => {
    setDetectingRclone(true);
    try {
      const res = await api.listRcloneRemotes();
      setRcloneRemotes(res.remotes);
      if (!res.available) {
        onNotify(res.error || 'rclone was not found on PATH.', 'error');
      } else if (res.remotes.length === 0) {
        onNotify('rclone found, but no remotes are configured yet (run `rclone config`).', 'error');
      } else {
        onNotify(`Found ${res.remotes.length} rclone remote(s).`, 'success');
      }
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to list rclone remotes', 'error');
    } finally {
      setDetectingRclone(false);
    }
  };

  const updateProfile = (idx: number, patch: Partial<PublishProfile>) => {
    const next = form.publishProfiles.map((p, i) => (i === idx ? { ...p, ...patch } : p));
    setForm({ ...form, publishProfiles: next });
  };

  const addProfile = (kind: PublishTargetKind) => {
    const base =
      kind === 'immich' ? 'immich' : kind === 'folder_ssh' ? 'ssh-gallery' : 'gallery';
    let id = base;
    let n = 2;
    while (form.publishProfiles.some((p) => p.id === id)) {
      id = `${base}-${n++}`;
    }
    const name =
      kind === 'immich'
        ? 'Immich Gallery'
        : kind === 'folder_ssh'
          ? 'Remote SSH Gallery'
          : 'Published Folder';
    const next: PublishProfile = {
      id,
      name,
      kind,
      localPath: '',
      sshHost: '',
      sshPort: 22,
      sshUser: '',
      sshKeyPath: '',
      remotePath: '',
      immichUrl: '',
      immichApiKey: '',
      immichAlbumNameTemplate: '{title}',
      maxEdgePx: 2560,
      jpegQuality: 85,
      defaultSelectionMode: 'all_non_rejected',
      defaultMinRating: 3,
      includedRootIds: [],
      sourceMode: 'auto',
      preferredExportSubfolder: '',
      metadataPolicy: 'keep_all',
    };
    setForm({ ...form, publishProfiles: [...form.publishProfiles, next] });
  };

  const removeProfile = (idx: number) => {
    if (form.publishProfiles.length <= 1) return;
    setForm({
      ...form,
      publishProfiles: form.publishProfiles.filter((_, i) => i !== idx),
    });
  };

  const handleTestProfile = async (profileId: string) => {
    setTestingProfileId(profileId);
    try {
      await handleSave();
      const res = await api.testPublishProfile(profileId);
      setProfileTestResults((prev) => ({ ...prev, [profileId]: res }));
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Profile test failed', 'error');
    } finally {
      setTestingProfileId(null);
    }
  };

  return (
    <div className="settings-grid">
      <section className="panel-card">
        <div className="card-header-row">
          <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
            <h2 style={{ margin: 0 }}>Local Workspace</h2>
            <ScopePill scope="archive" />
          </div>
          <DocGuideLink path="/setup/folder-structure" label="Setup guide" />
        </div>

        {form.archiveConfigWritable === false && (
          <div className="archive-readonly-banner">
            This archive folder is read-only. Portable archive settings (<span className="mono">.eridani/archive.json</span>)
            cannot be modified here, though device-local settings (editor, keys, local paths) still save to{' '}
            <span className="mono">~/.eridani/</span>.
          </div>
        )}

        <div className="field">
          <label htmlFor="cfg-archive-name">Archive Name</label>
          <input
            id="cfg-archive-name"
            className="input"
            value={form.archiveName ?? ''}
            placeholder="My Photo Archive"
            onChange={(e) => setForm({ ...form, archiveName: e.target.value })}
          />
          <span className="field-hint">
            Stored in <span className="mono">.eridani/archive.json</span> so it follows this archive across devices.
          </span>
        </div>

        <div className="field">
          <label htmlFor="cfg-local-root">Archive Folder</label>
          <div style={{ display: 'flex', gap: 8 }}>
            <input
              id="cfg-local-root"
              className="input mono"
              style={{ flex: 1, opacity: 0.85 }}
              value={form.localRoot}
              readOnly
            />
            <button
              id="btn-settings-switch-archive"
              type="button"
              className="btn btn-sm"
              onClick={onOpenArchiveLauncher}
            >
              <FolderOpen size={14} />
              Switch Archive…
            </button>
          </div>
          <span className="field-hint">
            Portable config file:{' '}
            <span className="mono">
              {form.archiveConfigPath || `${form.localRoot}/.eridani/archive.json`}
            </span>
          </span>
        </div>

        <label
          style={{
            display: 'flex',
            alignItems: 'center',
            gap: 8,
            fontSize: 12.5,
            color: 'var(--text-secondary)',
            cursor: 'pointer',
          }}
        >
          <input
            id="cfg-auto-open-last"
            type="checkbox"
            checked={Boolean(form.autoOpenLastArchive)}
            onChange={(e) => setForm({ ...form, autoOpenLastArchive: e.target.checked })}
          />
          <span>Automatically open my last archive on startup</span>
          <ScopePill scope="device" />
        </label>

        <div className="field">
          <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8, flexWrap: 'wrap' }}>
            <label style={{ margin: 0 }}>Library Roots</label>
            <div className="segmented">
              <button
                type="button"
                className={!isSingleRoot ? 'active' : ''}
                onClick={() => isSingleRoot && toggleSingleRootMode(false)}
              >
                Multi-Root
              </button>
              <button
                type="button"
                className={isSingleRoot ? 'active' : ''}
                onClick={() => !isSingleRoot && toggleSingleRootMode(true)}
              >
                Single-Root
              </button>
            </div>
          </div>

          <div style={{ display: 'flex', flexDirection: 'column', gap: 8, marginTop: 6 }}>
            {form.roots.map((root, idx) => (
              <div
                key={idx}
                style={{
                  display: 'grid',
                  gridTemplateColumns: isSingleRoot
                    ? '1fr 110px auto'
                    : '120px 1fr 105px auto auto',
                  gap: 8,
                  alignItems: 'center',
                }}
              >
                {!isSingleRoot && (
                  <input
                    className="input mono"
                    placeholder="Folder"
                    aria-label="Root folder path"
                    value={root.path}
                    onChange={(e) =>
                      updateRoot(idx, {
                        path: e.target.value,
                        id: slugifyRootId(e.target.value || root.id),
                      })
                    }
                  />
                )}
                <input
                  className="input"
                  placeholder="Display label"
                  aria-label="Root label"
                  value={root.label}
                  onChange={(e) => updateRoot(idx, { label: e.target.value })}
                />
                <select
                  className="select"
                  aria-label="Root icon"
                  value={root.icon}
                  onChange={(e) => updateRoot(idx, { icon: e.target.value })}
                >
                  {ROOT_ICONS.map((ic) => (
                    <option key={ic} value={ic}>
                      {ic}
                    </option>
                  ))}
                </select>
                <label
                  style={{
                    display: 'inline-flex',
                    alignItems: 'center',
                    gap: 5,
                    fontSize: 12,
                    color: 'var(--text-secondary)',
                    whiteSpace: 'nowrap',
                    cursor: 'pointer',
                  }}
                >
                  <input
                    type="checkbox"
                    checked={root.publishByDefault}
                    onChange={(e) => updateRoot(idx, { publishByDefault: e.target.checked })}
                  />
                  Publish
                </label>
                {!isSingleRoot && (
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm"
                    disabled={form.roots.length <= 1}
                    title="Remove root"
                    onClick={() => removeRoot(idx)}
                  >
                    <Trash2 size={13} />
                  </button>
                )}
              </div>
            ))}
          </div>

          {!isSingleRoot && (
            <div style={{ marginTop: 6 }}>
              <button type="button" className="btn btn-sm" onClick={addRoot}>
                <Plus size={13} />
                Add Root
              </button>
            </div>
          )}
          <span className="field-hint">
            Uncheck <strong>Publish</strong> to keep a root (e.g. client work or private shoots)
            hidden by default in the Publish tab.
          </span>
        </div>

        <div className="field">
          <label htmlFor="cfg-ingest-tpl">Ingest Folder Template</label>
          <input
            id="cfg-ingest-tpl"
            className="input mono"
            list="ingest-template-presets"
            value={form.ingestFolderTemplate}
            onChange={(e) => setForm({ ...form, ingestFolderTemplate: e.target.value })}
          />
          <datalist id="ingest-template-presets">
            {INGEST_TEMPLATES.map((t) => (
              <option key={t} value={t} />
            ))}
          </datalist>
          <span className="field-hint">
            Tokens: <span className="mono">{'{year}'}</span>,{' '}
            <span className="mono">{'{month}'}</span>,{' '}
            <span className="mono">{'{day}'}</span>,{' '}
            <span className="mono">{'{date}'}</span>,{' '}
            <span className="mono">{'{dateCompact}'}</span>,{' '}
            <span className="mono">{'{title}'}</span>.
          </span>
        </div>

        <div className="field">
          <label htmlFor="cfg-ingest-raw-sub">Ingest RAW Subfolder (optional)</label>
          <input
            id="cfg-ingest-raw-sub"
            className="input mono"
            placeholder="Leave blank for flat, or e.g. Raw"
            value={form.ingestRawSubfolder ?? ''}
            onChange={(e) => setForm({ ...form, ingestRawSubfolder: e.target.value })}
          />
          <span className="field-hint">
            When set (e.g. <span className="mono">Raw</span>), camera ingest places RAW files in
            that subfolder while companion JPEGs and videos stay in the album root.
          </span>
        </div>

        <div className="field">
          <label htmlFor="cfg-ingest-fn-tpl">Default Ingest Filename Template (optional)</label>
          <input
            id="cfg-ingest-fn-tpl"
            className="input mono"
            placeholder="Leave blank to preserve camera filenames"
            value={form.ingestFilenameTemplate ?? ''}
            onChange={(e) => setForm({ ...form, ingestFilenameTemplate: e.target.value })}
          />
          <span className="field-hint">
            Tokens: <span className="mono">{'{dateCompact}'}</span>,{' '}
            <span className="mono">{'{time}'}</span>, <span className="mono">{'{camera}'}</span>,{' '}
            <span className="mono">{'{lens}'}</span>, <span className="mono">{'{seq}'}</span>,{' '}
            <span className="mono">{'{seq:3}'}</span>, <span className="mono">{'{jobCode}'}</span>,{' '}
            <span className="mono">{'{orig}'}</span>.
          </span>
        </div>

        <div className="field">
          <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8 }}>
            <label style={{ margin: 0 }}>Ingest Metadata &amp; Rights Presets</label>
            <button
              type="button"
              className="btn btn-sm"
              onClick={() => {
                const next: IngestMetadataPreset = {
                  id: `preset-${Date.now().toString(36)}`,
                  name: 'New Preset',
                  creator: '',
                  copyright: '© {year} ',
                  usageTerms: '',
                  keywords: [],
                };
                setForm({
                  ...form,
                  ingestMetadataPresets: [...(form.ingestMetadataPresets ?? []), next],
                });
              }}
            >
              <Plus size={13} />
              Add Preset
            </button>
          </div>
          {(form.ingestMetadataPresets ?? []).length === 0 ? (
            <span className="field-hint">
              Create reusable presets to stamp Creator, Copyright (with{' '}
              <span className="mono">{'{year}'}</span> capture-year macro), Usage Terms, and default
              keywords into <span className="mono">.xmp</span> sidecars during camera ingest.
            </span>
          ) : (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 10, marginTop: 6 }}>
              {(form.ingestMetadataPresets ?? []).map((preset, idx) => {
                const updatePreset = (patch: Partial<IngestMetadataPreset>) => {
                  const list = [...(form.ingestMetadataPresets ?? [])];
                  list[idx] = { ...list[idx], ...patch };
                  setForm({ ...form, ingestMetadataPresets: list });
                };
                return (
                  <div key={preset.id} className="preset-editor-card">
                    <div style={{ display: 'flex', gap: 8, alignItems: 'center' }}>
                      <input
                        className="input"
                        placeholder="Preset name"
                        value={preset.name}
                        onChange={(e) => updatePreset({ name: e.target.value })}
                        style={{ flex: 1 }}
                      />
                      <button
                        type="button"
                        className="btn btn-sm btn-danger"
                        title="Remove preset"
                        onClick={() => {
                          const list = (form.ingestMetadataPresets ?? []).filter(
                            (_, i) => i !== idx,
                          );
                          setForm({ ...form, ingestMetadataPresets: list });
                        }}
                      >
                        <Trash2 size={13} />
                      </button>
                    </div>
                    <div className="field-row">
                      <input
                        className="input"
                        placeholder="Creator"
                        value={preset.creator ?? ''}
                        onChange={(e) => updatePreset({ creator: e.target.value })}
                      />
                      <input
                        className="input"
                        placeholder="Copyright (e.g. © {year} Name)"
                        value={preset.copyright ?? ''}
                        onChange={(e) => updatePreset({ copyright: e.target.value })}
                      />
                    </div>
                    <div className="field-row">
                      <input
                        className="input"
                        placeholder="Usage terms (optional)"
                        value={preset.usageTerms ?? ''}
                        onChange={(e) => updatePreset({ usageTerms: e.target.value })}
                      />
                      <input
                        className="input"
                        placeholder="Default keywords (comma-separated)"
                        value={(preset.keywords ?? []).join(', ')}
                        onChange={(e) =>
                          updatePreset({
                            keywords: e.target.value
                              .split(',')
                              .map((s) => s.trim())
                              .filter(Boolean),
                          })
                        }
                      />
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </section>

      <section className="panel-card">
        <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 10, flexWrap: 'wrap' }}>
          <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
            <h2 style={{ margin: 0 }}>Folder Structure &amp; Subfolder Roles</h2>
            <ScopePill scope="archive" />
            <DocGuideLink path="/setup/folder-structure#subfolder-roles-inside-albums" />
          </div>
          <button
            type="button"
            className="btn btn-sm"
            onClick={() => {
              setSourceSubfoldersText(DEFAULT_FOLDER_RULES.sourceSubfolders.join(', '));
              setExportSubfoldersText(DEFAULT_FOLDER_RULES.exportSubfolders.join(', '));
              setIgnoredSubfoldersText(DEFAULT_FOLDER_RULES.ignoredSubfolders.join(', '));
              setForm({
                ...form,
                folderRules: {
                  ...DEFAULT_FOLDER_RULES,
                  excludeExportsFromCloudSync: Boolean(
                    form.folderRules?.excludeExportsFromCloudSync,
                  ),
                },
              });
            }}
          >
            Reset Defaults
          </button>
        </div>
        <span className="field-hint" style={{ marginTop: -4 }}>
          Outer folders (up to 6 levels deep) stay flexible. Inside each album folder, matching
          subfolders are classified by role—unrecognized subfolders with media remain separate child
          albums and are protected during sync and offload.
        </span>

        <div className="field">
          <label htmlFor="cfg-source-subfolders">Source / Master Subfolders</label>
          <input
            id="cfg-source-subfolders"
            className="input mono"
            value={sourceSubfoldersText}
            onChange={(e) => setSourceSubfoldersText(e.target.value)}
          />
          <span className="field-hint">
            Comma-separated (case-insensitive). Files inside are merged with the album&apos;s master
            captures by stem.
          </span>
        </div>

        <div className="field">
          <label htmlFor="cfg-export-subfolders">Export / Derivative Subfolders</label>
          <input
            id="cfg-export-subfolders"
            className="input mono"
            value={exportSubfoldersText}
            onChange={(e) => setExportSubfoldersText(e.target.value)}
          />
          <span className="field-hint">
            Comma-separated (scanned recursively, e.g. <span className="mono">Exports/Web</span>,{' '}
            <span className="mono">Exports/Print</span>). Matched exports attach to their parent
            shot in Lightbox; unmatched exports appear as standalone export shots.
          </span>
        </div>

        <div className="field">
          <label htmlFor="cfg-ignored-subfolders">Ignored / Tool Subfolders</label>
          <input
            id="cfg-ignored-subfolders"
            className="input mono"
            value={ignoredSubfoldersText}
            onChange={(e) => setIgnoredSubfoldersText(e.target.value)}
          />
          <span className="field-hint">
            Comma-separated (dot-prefixed names like <span className="mono">.dtrash</span> are
            allowed). Skipped during album scanning and sync.
          </span>
        </div>

        <label
          style={{
            display: 'flex',
            alignItems: 'flex-start',
            gap: 8,
            fontSize: 12.5,
            color: 'var(--text-secondary)',
            cursor: 'pointer',
          }}
        >
          <input
            id="cfg-exclude-exports-sync"
            type="checkbox"
            style={{ marginTop: 2 }}
            checked={Boolean(form.folderRules?.excludeExportsFromCloudSync)}
            onChange={(e) =>
              setForm({
                ...form,
                folderRules: {
                  ...(form.folderRules ?? DEFAULT_FOLDER_RULES),
                  excludeExportsFromCloudSync: e.target.checked,
                },
              })
            }
          />
          <span>
            <strong>Exclude export subfolders from Cloud Sync</strong>
            <br />
            <span className="field-hint">
              Keeps derivative exports local-only. For safety, Verify &amp; Offload will refuse to
              offload an album while unbacked-up local export files remain on disk.
            </span>
          </span>
        </label>
      </section>

      <section className="panel-card">
        <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 10, flexWrap: 'wrap' }}>
          <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
            <h2 style={{ margin: 0 }}>RAW Editor &amp; Sidecars</h2>
            <ScopePill scope="device" />
            <DocGuideLink path="/setup/raw-editors" />
          </div>
          <button
            type="button"
            className="btn btn-sm"
            onClick={handleDetectEditors}
            disabled={detecting}
          >
            <Search size={13} />
            {detecting ? 'Detecting…' : 'Detect Installed'}
          </button>
        </div>

        {detectedEditors && detectedEditors.length > 0 && (
          <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap', alignItems: 'center' }}>
            <span style={{ fontSize: 12, color: 'var(--text-muted)' }}>Detected:</span>
            {detectedEditors.map((det) => (
              <button
                key={`${det.kind}-${det.appPath}`}
                type="button"
                className="btn btn-sm"
                onClick={() => applyDetectedEditor(det)}
              >
                Use {det.name}
                {det.cliAvailable ? ' (CLI)' : ''}
              </button>
            ))}
          </div>
        )}

        <div className="field-row">
          <div className="field">
            <label htmlFor="cfg-editor-kind">Editor Adapter</label>
            <select
              id="cfg-editor-kind"
              className="select"
              value={form.editor.kind}
              onChange={(e) => applyEditorPreset(e.target.value as EditorKind)}
            >
              <option value="rapid_raw">RapidRAW (.rrdata)</option>
              <option value="darktable">Darktable (.xmp history)</option>
              <option value="raw_therapee">RawTherapee (.pp3)</option>
              <option value="art">ART (.arp)</option>
              <option value="generic">Generic / External (XMP/DOP/COS)</option>
              <option value="custom">Custom CLI</option>
            </select>
          </div>
          <div className="field">
            <label htmlFor="cfg-editor-name">Display Name</label>
            <input
              id="cfg-editor-name"
              className="input"
              value={form.editor.name}
              onChange={(e) =>
                setForm({ ...form, editor: { ...form.editor, name: e.target.value } })
              }
            />
          </div>
        </div>

        <div className="field">
          <label htmlFor="cfg-editor-app">Editor App Path (macOS / Linux / Windows)</label>
          <div style={{ display: 'flex', gap: 8 }}>
            <input
              id="cfg-editor-app"
              className="input mono"
              style={{ flex: 1 }}
              value={form.editor.appPath}
              placeholder="Leave blank for OS default opener"
              onChange={(e) =>
                setForm({ ...form, editor: { ...form.editor, appPath: e.target.value } })
              }
            />
            {isDesktopApp() && (
              <button
                type="button"
                className="btn btn-sm"
                onClick={async () => {
                  const chosen = await pickNativeFile(form.editor.appPath);
                  if (chosen) {
                    setForm({ ...form, editor: { ...form.editor, appPath: chosen } });
                  }
                }}
              >
                <FolderOpen size={14} />
                Browse…
              </button>
            )}
          </div>
        </div>

        {form.editor.kind !== 'generic' && (
          <div className="field">
            <label htmlFor="cfg-editor-cli">Headless CLI Path (optional override)</label>
            <input
              id="cfg-editor-cli"
              className="input mono"
              placeholder="Auto-resolved from app path or PATH"
              value={form.editor.cliPath ?? ''}
              onChange={(e) =>
                setForm({
                  ...form,
                  editor: {
                    ...form.editor,
                    cliPath: e.target.value.trim() ? e.target.value : undefined,
                  },
                })
              }
            />
          </div>
        )}

        <div className="field">
          <label htmlFor="cfg-sidecar-exts">Extra Edit Sidecar Extensions (comma-separated)</label>
          <input
            id="cfg-sidecar-exts"
            className="input mono"
            placeholder="rrdata, pp3, arp"
            value={sidecarExtsText}
            onChange={(e) => setSidecarExtsText(e.target.value)}
          />
          <span className="field-hint">
            Built-in sidecars (<span className="mono">.rrdata</span>,{' '}
            <span className="mono">.pp3</span>, <span className="mono">.arp</span>,{' '}
            <span className="mono">.dop</span>, <span className="mono">.cos</span>, Darktable{' '}
            <span className="mono">.xmp</span>) are always recognized automatically.
          </span>
        </div>

        <div className="field">
          <label htmlFor="cfg-sidecar-sync-mode">Sidecar Metadata Sync Mode</label>
          <select
            id="cfg-sidecar-sync-mode"
            className="select"
            value={form.editor.sidecarSyncMode ?? 'standard_xmp'}
            onChange={(e) =>
              setForm({
                ...form,
                editor: {
                  ...form.editor,
                  sidecarSyncMode: e.target.value as SidecarSyncMode,
                },
              })
            }
          >
            <option value="standard_xmp">Standard XMP (.xmp only — default)</option>
            <option value="dual_sync">Dual-Sync (.xmp + RapidRAW .rrdata)</option>
            <option value="rapid_raw_native">RapidRAW Native (.rrdata primary)</option>
          </select>
          <span className="field-hint">
            In <strong>Dual-Sync</strong> mode, ratings, flags, labels, keywords, and rights updates
            write atomically to both <span className="mono">.xmp</span> and{' '}
            <span className="mono">.rrdata</span> while preserving RapidRAW adjustments and masks
            verbatim.
          </span>
        </div>

        {form.editor.kind === 'custom' && (
          <div className="field">
            <label htmlFor="cfg-editor-tpl">Custom Export CLI Template</label>
            <input
              id="cfg-editor-tpl"
              className="input mono"
              placeholder='my-raw-cli --in "{source}" --sidecar "{sidecar}" --out "{output}" --q {quality}'
              value={form.editor.exportCommandTemplate ?? ''}
              onChange={(e) =>
                setForm({
                  ...form,
                  editor: {
                    ...form.editor,
                    exportCommandTemplate: e.target.value,
                  },
                })
              }
            />
            <span className="field-hint">
              Executed directly (no shell). Tokens:{' '}
              <span className="mono">{'{source}'}</span>,{' '}
              <span className="mono">{'{sidecar}'}</span>,{' '}
              <span className="mono">{'{output}'}</span>,{' '}
              <span className="mono">{'{quality}'}</span>.
            </span>
          </div>
        )}
      </section>

      <section className="panel-card">
        <div className="card-header-row">
          <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
            <h2 style={{ margin: 0 }}>Cloud Storage Destination</h2>
            <ScopePill scope="archive" />
          </div>
          <DocGuideLink path="/setup/cloud-storage" label="Setup guide" />
        </div>
        <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
          <span style={{ fontSize: 12, color: 'var(--text-muted)' }}>Quick setup:</span>
          <button type="button" className="btn btn-sm" onClick={() => applyCloudPreset('cloud_folder')}>
            Cloud Sync Folder
          </button>
          <button type="button" className="btn btn-sm" onClick={() => applyCloudPreset('external_drive')}>
            External Drive / Share
          </button>
          <button type="button" className="btn btn-sm" onClick={() => applyCloudPreset('remote_ssh')}>
            Remote Server / NAS (SSH)
          </button>
          <button type="button" className="btn btn-sm" onClick={() => applyCloudPreset('rclone')}>
            rclone Remote (S3 / B2 / R2)
          </button>
        </div>

        <div className="field">
          <label htmlFor="cfg-cloud-label">Display Name</label>
          <input
            id="cfg-cloud-label"
            className="input"
            placeholder="Cloud Storage"
            value={form.cloudLabel}
            onChange={(e) => setForm({ ...form, cloudLabel: e.target.value })}
          />
          <span className="field-hint">
            Shown in navigation and compare views (e.g. Cloud Storage, External SSD, Home Cloud, iCloud Archive).
          </span>
        </div>

        <div className="segmented" style={{ alignSelf: 'flex-start' }}>
          <button
            className={form.cloudMode === 'ssh' ? 'active' : ''}
            onClick={() => setForm({ ...form, cloudMode: 'ssh', sandboxActive: false })}
          >
            SSH + rsync
          </button>
          <button
            className={form.cloudMode === 'rclone' ? 'active' : ''}
            onClick={() => setForm({ ...form, cloudMode: 'rclone', sandboxActive: false })}
          >
            rclone Remote
          </button>
          <button
            className={form.cloudMode === 'local' ? 'active' : ''}
            onClick={() => setForm({ ...form, cloudMode: 'local' })}
          >
            Local / Synced Folder
          </button>
        </div>

        {form.cloudMode === 'rclone' ? (
          <>
            <div className="field">
              <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8 }}>
                <label htmlFor="cfg-rclone-remote" style={{ margin: 0 }}>
                  rclone Remote Path
                </label>
                <button
                  type="button"
                  className="btn btn-sm"
                  onClick={handleDetectRcloneRemotes}
                  disabled={detectingRclone}
                >
                  <Search size={13} />
                  {detectingRclone ? 'Detecting…' : 'Detect Remotes'}
                </button>
              </div>
              <input
                id="cfg-rclone-remote"
                className="input mono"
                placeholder="b2:my-bucket/PhotoArchive"
                value={form.cloudRcloneRemote}
                onChange={(e) => setForm({ ...form, cloudRcloneRemote: e.target.value })}
              />
              {rcloneRemotes && rcloneRemotes.length > 0 && (
                <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap', marginTop: 6 }}>
                  {rcloneRemotes.map((r) => (
                    <button
                      key={r}
                      type="button"
                      className="btn btn-sm"
                      onClick={() => setForm({ ...form, cloudRcloneRemote: `${r}PhotoArchive` })}
                    >
                      {r}
                    </button>
                  ))}
                </div>
              )}
              <span className="field-hint">
                Supports S3, Backblaze B2, Cloudflare R2, WebDAV, Google Drive, OneDrive, and native
                Windows sync without WSL/Cygwin <span className="mono">rsync</span>.
              </span>
            </div>

            <div className="field">
              <label htmlFor="cfg-rclone-bin" style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                <span>rclone Binary Path (optional)</span>
                <ScopePill scope="device" />
              </label>
              <input
                id="cfg-rclone-bin"
                className="input mono"
                placeholder="rclone"
                value={form.cloudRcloneBin}
                onChange={(e) => setForm({ ...form, cloudRcloneBin: e.target.value })}
              />
            </div>
          </>
        ) : form.cloudMode === 'ssh' ? (
          <>
            <div className="field-row">
              <div className="field">
                <label htmlFor="cfg-ssh-host">Hostname or IP</label>
                <input
                  id="cfg-ssh-host"
                  className="input mono"
                  placeholder="cloud.example.com or 192.168.1.50"
                  value={form.cloudSshHost}
                  onChange={(e) => setForm({ ...form, cloudSshHost: e.target.value })}
                />
              </div>
              <div className="field">
                <label htmlFor="cfg-ssh-port">SSH Port</label>
                <input
                  id="cfg-ssh-port"
                  type="number"
                  className="input mono"
                  value={form.cloudSshPort}
                  onChange={(e) => setForm({ ...form, cloudSshPort: Number(e.target.value) || 22 })}
                />
              </div>
            </div>

            <div className="field-row">
              <div className="field">
                <label htmlFor="cfg-ssh-user">SSH Username</label>
                <input
                  id="cfg-ssh-user"
                  className="input mono"
                  placeholder="username"
                  value={form.cloudSshUser}
                  onChange={(e) => setForm({ ...form, cloudSshUser: e.target.value })}
                />
              </div>
              <div className="field">
                <label htmlFor="cfg-ssh-key" style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                  <span>SSH Private Key Path</span>
                  <ScopePill scope="device" />
                </label>
                <input
                  id="cfg-ssh-key"
                  className="input mono"
                  value={form.cloudSshKeyPath}
                  onChange={(e) => setForm({ ...form, cloudSshKeyPath: e.target.value })}
                />
              </div>
            </div>

            <div className="field">
              <label htmlFor="cfg-remote-path">Remote Master Archive Path</label>
              <input
                id="cfg-remote-path"
                className="input mono"
                placeholder="/path/to/PhotoArchive"
                value={form.cloudRemotePath}
                onChange={(e) => setForm({ ...form, cloudRemotePath: e.target.value })}
              />
            </div>
          </>
        ) : (
          <div className="field">
            <label htmlFor="cfg-cloud-local" style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
              <span>Synced Folder, External Drive, or Mounted Share Path</span>
              <ScopePill scope="device" />
            </label>
            <div style={{ display: 'flex', gap: 8 }}>
              <input
                id="cfg-cloud-local"
                className="input mono"
                style={{ flex: 1 }}
                placeholder="/path/to/CloudDrive/PhotoArchive"
                value={form.cloudLocalPath}
                onChange={(e) => setForm({ ...form, cloudLocalPath: e.target.value })}
              />
              {isDesktopApp() && (
                <button
                  type="button"
                  className="btn btn-sm"
                  onClick={async () => {
                    const chosen = await pickNativeDirectory(form.cloudLocalPath);
                    if (chosen) setForm({ ...form, cloudLocalPath: chosen });
                  }}
                >
                  <FolderOpen size={14} />
                  Browse…
                </button>
              )}
            </div>
            <span className="field-hint">
              Works with iCloud Drive, Dropbox, Google Drive, OneDrive, Nextcloud, USB SSDs, or SMB/NFS mounts.
            </span>
          </div>
        )}

        <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
          <button id="btn-test-cloud" className="btn" onClick={handleTestCloud} disabled={testing}>
            <Plug size={14} />
            {testing ? 'Testing Connection...' : 'Test Cloud Connection'}
          </button>

          {testResult && (
            <span
              style={{
                display: 'inline-flex',
                alignItems: 'center',
                gap: 6,
                fontSize: 12.5,
                color: testResult.reachable ? 'var(--status-synced)' : 'var(--status-danger)',
              }}
            >
              {testResult.reachable ? <CheckCircle2 size={15} /> : <XCircle size={15} />}
              {testResult.message}
              {testResult.latencyMs !== undefined ? ` (${testResult.latencyMs}ms)` : ''}
            </span>
          )}
        </div>
      </section>

      <section className="panel-card">
        <div
          style={{
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'space-between',
            gap: 10,
            flexWrap: 'wrap',
          }}
        >
          <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
            <h2 style={{ margin: 0 }}>Publish Profiles</h2>
            <ScopePill scope="archive" />
            <DocGuideLink path="/setup/publish-profiles" />
          </div>
          <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
            <button
              type="button"
              className="btn btn-sm"
              onClick={() => addProfile('folder_local')}
            >
              <Plus size={13} />
              Folder
            </button>
            <button
              type="button"
              className="btn btn-sm"
              onClick={() => addProfile('folder_ssh')}
            >
              <Plus size={13} />
              SSH
            </button>
            <button
              type="button"
              className="btn btn-sm"
              onClick={() => addProfile('immich')}
            >
              <Plus size={13} />
              Immich
            </button>
          </div>
        </div>

        <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
          {form.publishProfiles.map((profile, idx) => {
            const tr = profileTestResults[profile.id];
            return (
              <div
                key={profile.id}
                style={{
                  padding: 14,
                  borderRadius: 8,
                  background: 'var(--bg-canvas)',
                  border: '1px solid var(--border-subtle)',
                  display: 'flex',
                  flexDirection: 'column',
                  gap: 10,
                }}
              >
                <div className="field-row" style={{ alignItems: 'flex-end' }}>
                  <div className="field">
                    <label>Profile Name</label>
                    <input
                      className="input"
                      value={profile.name}
                      onChange={(e) => updateProfile(idx, { name: e.target.value })}
                    />
                  </div>
                  <div className="field">
                    <label>Target Kind</label>
                    <select
                      className="select"
                      value={profile.kind}
                      onChange={(e) =>
                        updateProfile(idx, { kind: e.target.value as PublishTargetKind })
                      }
                    >
                      <option value="folder_local">Local / Synced Folder</option>
                      <option value="folder_ssh">Remote Server (SSH + rsync)</option>
                      <option value="immich">Immich API</option>
                    </select>
                  </div>
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm"
                    disabled={form.publishProfiles.length <= 1}
                    title="Remove publish profile"
                    onClick={() => removeProfile(idx)}
                  >
                    <Trash2 size={14} />
                  </button>
                </div>

                {profile.kind === 'folder_local' && (
                  <div className="field">
                    <label style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                      <span>Published Folder Path</span>
                      <ScopePill scope="device" />
                    </label>
                    <div style={{ display: 'flex', gap: 8 }}>
                      <input
                        className="input mono"
                        style={{ flex: 1 }}
                        placeholder="/path/to/Published"
                        value={profile.localPath}
                        onChange={(e) => updateProfile(idx, { localPath: e.target.value })}
                      />
                      {isDesktopApp() && (
                        <button
                          type="button"
                          className="btn btn-sm"
                          onClick={async () => {
                            const chosen = await pickNativeDirectory(profile.localPath);
                            if (chosen) updateProfile(idx, { localPath: chosen });
                          }}
                        >
                          <FolderOpen size={14} />
                          Browse…
                        </button>
                      )}
                    </div>
                  </div>
                )}

                {profile.kind === 'folder_ssh' && (
                  <>
                    <div className="field">
                      <label>Remote Publish Path</label>
                      <input
                        className="input mono"
                        placeholder="/path/to/Published"
                        value={profile.remotePath}
                        onChange={(e) => updateProfile(idx, { remotePath: e.target.value })}
                      />
                      <span className="field-hint">
                        Leave SSH Host blank to reuse your Cloud Storage SSH credentials.
                      </span>
                    </div>
                    <div className="field-row">
                      <div className="field">
                        <label>SSH Host Override (optional)</label>
                        <input
                          className="input mono"
                          placeholder="(reuse cloud SSH)"
                          value={profile.sshHost}
                          onChange={(e) => updateProfile(idx, { sshHost: e.target.value })}
                        />
                      </div>
                      <div className="field">
                        <label>SSH User (optional)</label>
                        <input
                          className="input mono"
                          value={profile.sshUser}
                          onChange={(e) => updateProfile(idx, { sshUser: e.target.value })}
                        />
                      </div>
                    </div>
                  </>
                )}

                {profile.kind === 'immich' && (
                  <>
                    <div className="field-row">
                      <div className="field">
                        <label>Immich Server URL</label>
                        <input
                          className="input mono"
                          placeholder="https://photos.example.com"
                          value={profile.immichUrl}
                          onChange={(e) => updateProfile(idx, { immichUrl: e.target.value })}
                        />
                      </div>
                      <div className="field">
                        <label style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                          <span>API Key</span>
                          <ScopePill scope="device" />
                        </label>
                        <input
                          type="password"
                          className="input mono"
                          placeholder="x-api-key"
                          value={profile.immichApiKey}
                          onChange={(e) => updateProfile(idx, { immichApiKey: e.target.value })}
                        />
                      </div>
                    </div>
                    <div className="field">
                      <label>Immich Album Name Template</label>
                      <input
                        className="input mono"
                        placeholder="{title}"
                        value={profile.immichAlbumNameTemplate}
                        onChange={(e) =>
                          updateProfile(idx, { immichAlbumNameTemplate: e.target.value })
                        }
                      />
                      <span className="field-hint">
                        Tokens: <span className="mono">{'{title}'}</span>,{' '}
                        <span className="mono">{'{folderName}'}</span>,{' '}
                        <span className="mono">{'{datePrefix}'}</span>,{' '}
                        <span className="mono">{'{year}'}</span>,{' '}
                        <span className="mono">{'{root}'}</span>.
                      </span>
                    </div>
                  </>
                )}

                <div className="field-row">
                  <div className="field">
                    <label>Max Long Edge (px)</label>
                    <input
                      type="number"
                      min={0}
                      max={12000}
                      className="input mono"
                      value={profile.maxEdgePx}
                      onChange={(e) =>
                        updateProfile(idx, {
                          maxEdgePx: Math.max(0, Number(e.target.value) || 0),
                        })
                      }
                    />
                  </div>
                  <div className="field">
                    <label>JPEG Quality (60–100)</label>
                    <input
                      type="number"
                      min={60}
                      max={100}
                      className="input mono"
                      value={profile.jpegQuality}
                      onChange={(e) =>
                        updateProfile(idx, {
                          jpegQuality: Math.min(100, Math.max(60, Number(e.target.value) || 85)),
                        })
                      }
                    />
                  </div>
                  <div className="field">
                    <label>Default Filter</label>
                    <select
                      className="select"
                      value={profile.defaultSelectionMode}
                      onChange={(e) =>
                        updateProfile(idx, {
                          defaultSelectionMode: e.target.value as PublishSelectionMode,
                        })
                      }
                    >
                      <option value="all_non_rejected">All non-rejected</option>
                      <option value="picks_only">Picks only</option>
                      <option value="min_rating">Min star rating</option>
                    </select>
                  </div>
                </div>

                <div className="field-row">
                  <div className="field">
                    <label>Source Mode</label>
                    <select
                      className="select"
                      value={profile.sourceMode ?? 'auto'}
                      onChange={(e) =>
                        updateProfile(idx, {
                          sourceMode: e.target.value as PublishSourceMode,
                        })
                      }
                    >
                      <option value="auto">Auto (Editor CLI / Preview)</option>
                      <option value="prefer_export">Prefer Export Subfolder</option>
                      <option value="export_only">Export Subfolder Only</option>
                    </select>
                  </div>
                  {(profile.sourceMode ?? 'auto') !== 'auto' && (
                    <div className="field">
                      <label>Preferred Export Subfolder (optional)</label>
                      <input
                        className="input mono"
                        placeholder="e.g. Exports/Web (blank = any export)"
                        value={profile.preferredExportSubfolder ?? ''}
                        onChange={(e) =>
                          updateProfile(idx, { preferredExportSubfolder: e.target.value })
                        }
                      />
                    </div>
                  )}
                  <div className="field">
                    <label>Metadata &amp; Privacy</label>
                    <select
                      className="select"
                      value={profile.metadataPolicy ?? 'keep_all'}
                      onChange={(e) =>
                        updateProfile(idx, {
                          metadataPolicy: e.target.value as MetadataPolicy,
                        })
                      }
                    >
                      <option value="keep_all">Keep all EXIF + ICC</option>
                      <option value="strip_gps">Strip GPS location (keep camera EXIF + ICC)</option>
                      <option value="strip_all">Strip all EXIF/XMP (keep ICC color profile)</option>
                    </select>
                  </div>
                </div>

                <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
                  <button
                    type="button"
                    className="btn btn-sm"
                    disabled={testingProfileId === profile.id}
                    onClick={() => handleTestProfile(profile.id)}
                  >
                    <Plug size={13} />
                    {testingProfileId === profile.id ? 'Testing…' : 'Test Target'}
                  </button>
                  {tr && (
                    <span
                      style={{
                        display: 'inline-flex',
                        alignItems: 'center',
                        gap: 6,
                        fontSize: 12,
                        color: tr.reachable ? 'var(--status-synced)' : 'var(--status-danger)',
                      }}
                    >
                      {tr.reachable ? <CheckCircle2 size={14} /> : <XCircle size={14} />}
                      {tr.message}
                    </span>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      </section>

      <section className="panel-card">
        <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
          <h2 style={{ margin: 0 }}>Preview &amp; Cache Performance</h2>
          <ScopePill scope="device" />
        </div>
        <div style={{ fontSize: 13, color: 'var(--text-secondary)', lineHeight: 1.55 }}>
          Control background Lightbox preview warming, automatic RAW edit rendering, and the soft
          LRU disk budget for disposable WebP thumbnails and previews. Offline cloud proxies stored
          in <span className="mono">redb</span> are never evicted.
        </div>

        <label className="checkbox-row" style={{ display: 'flex', alignItems: 'center', gap: 8, cursor: 'pointer' }}>
          <input
            type="checkbox"
            checked={form.autoWarmPreviews ?? true}
            onChange={(e) => setForm({ ...form, autoWarmPreviews: e.target.checked })}
          />
          <span>Background preview warming (generate 1800px previews while browsing &amp; after ingest)</span>
        </label>

        <div className="field-row">
          <div className="field">
            <label htmlFor="cfg-auto-warm-edits">Auto-render edited RAW previews</label>
            <select
              id="cfg-auto-warm-edits"
              className="select"
              value={form.autoWarmEditedPreviews ?? 'open_album_and_save'}
              onChange={(e) =>
                setForm({
                  ...form,
                  autoWarmEditedPreviews: e.target.value as AutoWarmEditsMode,
                })
              }
            >
              <option value="open_album_and_save">Open Album &amp; Sidecar Save (Recommended)</option>
              <option value="sidecar_save">Sidecar Save Only</option>
              <option value="off">Manual Only</option>
            </select>
            <span className="field-hint">
              Runs in a dedicated low-priority slot so clicking any photo in Lightbox stays responsive.
            </span>
          </div>
          <div className="field">
            <label htmlFor="cfg-cache-budget-mb">Preview Cache Disk Budget (MB)</label>
            <input
              id="cfg-cache-budget-mb"
              type="number"
              className="input mono"
              min={128}
              max={65536}
              step={128}
              value={form.previewCacheMaxMb ?? 2048}
              onChange={(e) =>
                setForm({
                  ...form,
                  previewCacheMaxMb: Math.min(
                    65536,
                    Math.max(128, Number(e.target.value) || 2048),
                  ),
                })
              }
            />
            <span className="field-hint">
              Default: 2048 MB (2 GB). Oldest unused previews are pruned automatically when exceeded.
            </span>
          </div>
        </div>
      </section>

      <section className="panel-card">
        <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
          <h2 style={{ margin: 0 }}>Custom Ingest Folders</h2>
          <ScopePill scope="device" />
        </div>
        <div className="field">
          <label htmlFor="cfg-extra-devices">Additional Device Paths (one per line)</label>
          <textarea
            id="cfg-extra-devices"
            className="input mono"
            rows={3}
            placeholder="/path/to/CameraDump"
            value={extraPathsText}
            onChange={(e) => setExtraPathsText(e.target.value)}
            style={{ resize: 'vertical' }}
          />
          <span className="field-hint">
            SD cards and removable drives are detected automatically on macOS, Linux, and Windows.
          </span>
        </div>

        <div style={{ display: 'flex', gap: 10 }}>
          <button id="btn-save-settings" className="btn btn-primary" onClick={handleSave} disabled={saving}>
            <Save size={14} />
            {saving ? 'Saving...' : 'Save Settings'}
          </button>
        </div>
      </section>

      <section className="panel-card">
        <h2>Safe Local Sandbox</h2>
        <div style={{ fontSize: 13, color: 'var(--text-secondary)', lineHeight: 1.55 }}>
          Seeds an isolated local workspace, simulated cloud archive, published gallery target, and
          sample SD card inside{' '}
          <span className="mono">{sandbox?.sandboxRoot ?? '~/.eridani/sandbox'}</span> so you can
          safely test ingest, RAW+JPEG grouping, multi-editor sidecar diffs (
          <span className="mono">.rrdata</span> / <span className="mono">.pp3</span>), flexible
          nested folders, and checksum-verified offloading before connecting your real cloud storage.
        </div>
        <div>
          <button
            id="btn-reseed-sandbox"
            className="btn"
            onClick={onLaunchSandbox}
            disabled={launchingSandbox}
          >
            <Sparkles size={14} />
            {launchingSandbox
              ? 'Initializing Sandbox...'
              : sandbox?.active
                ? 'Reset Local Sandbox'
                : 'Launch Safe Local Sandbox'}
          </button>
        </div>
      </section>
    </div>
  );
}
