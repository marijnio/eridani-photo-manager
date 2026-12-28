import { useEffect, useState } from 'react';
import {
  CheckCircle2,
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
  CloudConnectionStatus,
  CloudMode,
  DetectedEditor,
  EditorConfig,
  EditorKind,
  LibraryRoot,
  SandboxStatus,
} from '@eridani/shared';
import { api } from '../api/client';
import { isDesktopApp, pickNativeDirectory, pickNativeFile } from '../api/desktop';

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
  '{dateCompact} {title}',
  '{year}/{title}',
];

function slugifyRootId(raw: string): string {
  const s = raw
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '');
  return s || 'root';
}

interface SettingsViewProps {
  config: AppConfig | null;
  sandbox: SandboxStatus | null;
  onConfigSaved: (next: AppConfig) => void;
  onLaunchSandbox: () => Promise<void>;
  launchingSandbox: boolean;
  onNotify: (msg: string, kind?: 'success' | 'error') => void;
}

export function SettingsView({
  config,
  sandbox,
  onConfigSaved,
  onLaunchSandbox,
  launchingSandbox,
  onNotify,
}: SettingsViewProps) {
  const [form, setForm] = useState<AppConfig | null>(config);
  const [extraPathsText, setExtraPathsText] = useState('');
  const [sidecarExtsText, setSidecarExtsText] = useState('');
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<CloudConnectionStatus | null>(null);
  const [detecting, setDetecting] = useState(false);
  const [detectedEditors, setDetectedEditors] = useState<DetectedEditor[] | null>(null);

  useEffect(() => {
    if (config) {
      setForm(config);
      setExtraPathsText(config.extraDevicePaths.join('\n'));
      setSidecarExtsText(config.editor.sidecarExtensions.join(', '));
    }
  }, [config]);

  if (!form) return null;

  const effectivePublishMode: CloudMode = form.publishMode ?? form.cloudMode;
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
      const { config: saved } = await api.updateConfig({
        ...form,
        editor: {
          ...form.editor,
          sidecarExtensions,
        },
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

  const applyCloudPreset = (preset: 'cloud_folder' | 'external_drive' | 'remote_ssh') => {
    if (preset === 'cloud_folder') {
      setForm({ ...form, cloudMode: 'local', cloudLabel: 'Cloud Storage' });
    } else if (preset === 'external_drive') {
      setForm({ ...form, cloudMode: 'local', cloudLabel: 'External Drive' });
    } else {
      setForm({
        ...form,
        cloudMode: 'ssh',
        cloudLabel: 'Private Cloud',
        sandboxActive: false,
      });
    }
  };

  return (
    <div className="settings-grid">
      <section className="panel-card">
        <h2>Local Workspace</h2>
        <div className="field">
          <label htmlFor="cfg-local-root">Local Archive Root Path</label>
          <div style={{ display: 'flex', gap: 8 }}>
            <input
              id="cfg-local-root"
              className="input mono"
              style={{ flex: 1 }}
              value={form.localRoot}
              onChange={(e) => setForm({ ...form, localRoot: e.target.value, sandboxActive: false })}
            />
            {isDesktopApp() && (
              <button
                type="button"
                className="btn btn-sm"
                onClick={async () => {
                  const chosen = await pickNativeDirectory(form.localRoot);
                  if (chosen) setForm({ ...form, localRoot: chosen, sandboxActive: false });
                }}
              >
                <FolderOpen size={14} />
                Browse…
              </button>
            )}
          </div>
          <span className="field-hint">
            Eridani discovers albums automatically at any depth (1–6 folders) inside your configured
            library roots.
          </span>
        </div>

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
            <span className="mono">{'{date}'}</span>,{' '}
            <span className="mono">{'{dateCompact}'}</span>,{' '}
            <span className="mono">{'{title}'}</span>.
          </span>
        </div>
      </section>

      <section className="panel-card">
        <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 10, flexWrap: 'wrap' }}>
          <h2 style={{ margin: 0 }}>RAW Editor &amp; Sidecars</h2>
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
        <h2>Cloud Storage Destination</h2>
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
            Remote Server (SSH + rsync)
          </button>
          <button
            className={form.cloudMode === 'local' ? 'active' : ''}
            onClick={() => setForm({ ...form, cloudMode: 'local' })}
          >
            Local / Cloud Sync Folder
          </button>
        </div>

        {form.cloudMode === 'ssh' ? (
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
                <label htmlFor="cfg-ssh-key">SSH Private Key Path</label>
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
            <label htmlFor="cfg-cloud-local">Synced Folder, External Drive, or Mounted Share Path</label>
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
        <h2>Published Gallery Export</h2>
        <div className="field">
          <label htmlFor="cfg-publish-label">Gallery Name</label>
          <input
            id="cfg-publish-label"
            className="input"
            placeholder="Published Gallery"
            value={form.publishLabel}
            onChange={(e) => setForm({ ...form, publishLabel: e.target.value })}
          />
        </div>

        <div className="segmented" style={{ alignSelf: 'flex-start' }}>
          <button
            className={effectivePublishMode === 'ssh' ? 'active' : ''}
            onClick={() => setForm({ ...form, publishMode: 'ssh' })}
          >
            Remote Server (SSH + rsync)
          </button>
          <button
            className={effectivePublishMode === 'local' ? 'active' : ''}
            onClick={() => setForm({ ...form, publishMode: 'local' })}
          >
            Local / Synced Folder
          </button>
        </div>

        {effectivePublishMode === 'ssh' ? (
          <div className="field">
            <label htmlFor="cfg-photos-path">Published Gallery Remote Path</label>
            <input
              id="cfg-photos-path"
              className="input mono"
              placeholder="/path/to/Published"
              value={form.publishRemotePath}
              onChange={(e) => setForm({ ...form, publishRemotePath: e.target.value })}
            />
            <span className="field-hint">
              Uses the SSH host, port, user, and key configured above.
            </span>
          </div>
        ) : (
          <div className="field">
            <label htmlFor="cfg-photos-local">Published Gallery Folder Path</label>
            <div style={{ display: 'flex', gap: 8 }}>
              <input
                id="cfg-photos-local"
                className="input mono"
                style={{ flex: 1 }}
                placeholder="/path/to/Published"
                value={form.publishLocalPath}
                onChange={(e) => setForm({ ...form, publishLocalPath: e.target.value })}
              />
              {isDesktopApp() && (
                <button
                  type="button"
                  className="btn btn-sm"
                  onClick={async () => {
                    const chosen = await pickNativeDirectory(form.publishLocalPath);
                    if (chosen) setForm({ ...form, publishLocalPath: chosen });
                  }}
                >
                  <FolderOpen size={14} />
                  Browse…
                </button>
              )}
            </div>
          </div>
        )}

        <div className="field-row">
          <div className="field">
            <label htmlFor="cfg-publish-max-edge">Max Long Edge (px)</label>
            <input
              id="cfg-publish-max-edge"
              type="number"
              min={0}
              max={12000}
              className="input mono"
              value={form.publishMaxEdgePx}
              onChange={(e) =>
                setForm({ ...form, publishMaxEdgePx: Math.max(0, Number(e.target.value) || 0) })
              }
            />
            <span className="field-hint">
              Recommended: <span className="mono">2560</span>. Set <span className="mono">0</span> for full resolution.
            </span>
          </div>
          <div className="field">
            <label htmlFor="cfg-publish-quality">JPEG Quality (60–100)</label>
            <input
              id="cfg-publish-quality"
              type="number"
              min={60}
              max={100}
              className="input mono"
              value={form.publishJpegQuality}
              onChange={(e) =>
                setForm({
                  ...form,
                  publishJpegQuality: Math.min(100, Math.max(60, Number(e.target.value) || 85)),
                })
              }
            />
          </div>
        </div>
      </section>

      <section className="panel-card">
        <h2>Custom Ingest Folders</h2>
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
