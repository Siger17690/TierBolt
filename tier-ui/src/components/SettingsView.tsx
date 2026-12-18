import { useEffect, useState } from 'react';
import { Save, KeyRound, Shield, Eye, EyeOff, Check, FolderOpen } from 'lucide-react';
import { applyFontSize, backend, formatBytes, type AppSettings, type ThemeMode } from '../lib/backend';
import { t, type FontSize, type Language } from '../lib/i18n';

interface SettingsViewProps {
  settings: AppSettings;
  ssdUsedBytes: number;
  onSaveSettings: (next: AppSettings) => void;
}

export function SettingsView({ settings, ssdUsedBytes, onSaveSettings }: SettingsViewProps) {
  const [draft, setDraft] = useState<AppSettings>({ ...settings });
  const [autoStart, setAutoStart] = useState(false);
  const [showKey, setShowKey] = useState(false);

  useEffect(() => {
    void backend.getAutoStart().then(setAutoStart).catch(() => {});
  }, []);
  useEffect(() => {
    setDraft({ ...settings });
    setWhitelistInput(settings.whitelistExtensions.join(', '));
    setBlacklistExtInput(settings.blacklistExtensions.join(', '));
    setBlacklistDirInput(settings.blacklistDirs.join(', '));
  }, [settings]);
  const [savedToast, setSavedToast] = useState(false);
  const [whitelistInput, setWhitelistInput] = useState(settings.whitelistExtensions.join(', '));
  const [blacklistExtInput, setBlacklistExtInput] = useState(settings.blacklistExtensions.join(', '));
  const [blacklistDirInput, setBlacklistDirInput] = useState(settings.blacklistDirs.join(', '));

  const parseCsv = (val: string) =>
    val
      .split(',')
      .map((s) => s.trim())
      .filter(Boolean);

  const handleSave = () => {
    const next: AppSettings = {
      ...draft,
      whitelistExtensions: parseCsv(whitelistInput),
      blacklistExtensions: parseCsv(blacklistExtInput),
      blacklistDirs: parseCsv(blacklistDirInput),
    };
    onSaveSettings(next);
    setSavedToast(true);
    setTimeout(() => setSavedToast(false), 2000);
  };

  return (
    <div className="space-y-6">
      <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
        <div>
          <h1 className="text-xl font-medium text-[var(--text-primary)]">
            {t(draft.language, 'set.title')}
          </h1>
          <p className="mt-1 text-sm text-[var(--text-secondary)]">
            {t(draft.language, 'set.subtitle')}
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            onClick={() => void backend.openLogFolder()}
            className="inline-flex h-9 items-center gap-2 rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-3.5 text-sm font-medium text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]"
          >
            <FolderOpen className="h-4 w-4" strokeWidth={1.5} />
            {t(draft.language, 'set.openLogs')}
          </button>
          <button
            onClick={handleSave}
            className="inline-flex h-9 items-center gap-2 rounded-lg bg-[var(--btn-primary-bg)] px-4 text-sm font-medium text-[var(--btn-primary-text)] transition-colors hover:bg-[var(--btn-primary-hover)]"
          >
            {savedToast ? (
              <Check className="h-4 w-4" strokeWidth={1.5} />
            ) : (
              <Save className="h-4 w-4" strokeWidth={1.5} />
            )}
            {savedToast ? t(draft.language, 'set.saved') : t(draft.language, 'set.save')}
          </button>
        </div>
      </div>

      {/* Appearance, Language & Font Size */}
      <div className="space-y-4 rounded-xl border border-[var(--border-hairline)] bg-[var(--bg-surface)] p-5">
        <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
          <div>
            <h2 className="text-sm font-medium text-[var(--text-primary)]">
              {t(draft.language, 'set.appearance')}
            </h2>
            <p className="mt-0.5 text-xs text-[var(--text-secondary)]">
              {t(draft.language, 'set.appearanceSub')}
            </p>
          </div>
          <div className="inline-flex rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-canvas)] p-1">
            {(['system', 'dark', 'light'] as ThemeMode[]).map((mode) => {
              const active = draft.theme === mode;
              return (
                <button
                  key={mode}
                  type="button"
                  onClick={() => setDraft({ ...draft, theme: mode })}
                  className={`rounded-md px-3 py-1 text-xs font-medium capitalize transition-colors ${
                    active
                      ? 'bg-[var(--btn-primary-bg)] text-[var(--btn-primary-text)]'
                      : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
                  }`}
                >
                  {mode}
                </button>
              );
            })}
          </div>
        </div>

        <div className="flex flex-col gap-3 border-t border-[var(--border-subtle)] pt-4 sm:flex-row sm:items-center sm:justify-between">
          <div>
            <h2 className="text-sm font-medium text-[var(--text-primary)]">
              {t(draft.language, 'set.language')}
            </h2>
            <p className="mt-0.5 text-xs text-[var(--text-secondary)]">
              {t(draft.language, 'set.languageSub')}
            </p>
          </div>
          <div className="inline-flex rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-canvas)] p-1">
            {([
              { id: 'th', label: 'ไทย' },
              { id: 'en', label: 'English' },
            ] as { id: Language; label: string }[]).map((opt) => {
              const active = (draft.language ?? 'th') === opt.id;
              return (
                <button
                  key={opt.id}
                  type="button"
                  onClick={() => {
                    const updated = { ...draft, language: opt.id };
                    setDraft(updated);
                    onSaveSettings(updated);
                  }}
                  className={`rounded-md px-3 py-1 text-xs font-medium transition-colors ${
                    active
                      ? 'bg-[var(--btn-primary-bg)] text-[var(--btn-primary-text)]'
                      : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
                  }`}
                >
                  {opt.label}
                </button>
              );
            })}
          </div>
        </div>

        <div className="flex flex-col gap-3 border-t border-[var(--border-subtle)] pt-4 sm:flex-row sm:items-center sm:justify-between">
          <div>
            <h2 className="text-sm font-medium text-[var(--text-primary)]">
              {t(draft.language, 'set.fontSize')}
            </h2>
            <p className="mt-0.5 text-xs text-[var(--text-secondary)]">
              {t(draft.language, 'set.fontSizeSub')}
            </p>
          </div>
          <div className="inline-flex rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-canvas)] p-1">
            {([
              { id: 'sm', label: t(draft.language, 'set.fontSm') },
              { id: 'md', label: t(draft.language, 'set.fontMd') },
              { id: 'lg', label: t(draft.language, 'set.fontLg') },
            ] as { id: FontSize; label: string }[]).map((opt) => {
              const active = (draft.fontSize ?? 'md') === opt.id;
              return (
                <button
                  key={opt.id}
                  type="button"
                  onClick={() => {
                    const updated = { ...draft, fontSize: opt.id };
                    setDraft(updated);
                    applyFontSize(opt.id);
                    onSaveSettings(updated);
                  }}
                  className={`rounded-md px-3 py-1 text-xs font-medium transition-colors ${
                    active
                      ? 'bg-[var(--btn-primary-bg)] text-[var(--btn-primary-text)]'
                      : 'text-[var(--text-secondary)] hover:text-[var(--text-primary)]'
                  }`}
                >
                  {opt.label}
                </button>
              );
            })}
          </div>
        </div>

        <div className="flex flex-col gap-3 border-t border-[var(--border-subtle)] pt-4 sm:flex-row sm:items-center sm:justify-between">
          <div>
            <h2 className="text-sm font-medium text-[var(--text-primary)]">
              {t(draft.language, 'set.autostart')}
            </h2>
            <p className="mt-0.5 text-xs text-[var(--text-secondary)]">
              {t(draft.language, 'set.autostartSub')}
            </p>
          </div>
          <button
            type="button"
            role="switch"
            aria-checked={autoStart}
            aria-label={t(draft.language, 'set.autostart')}
            onClick={() => {
              const next = !autoStart;
              setAutoStart(next);
              void backend.setAutoStart(next).catch(() => setAutoStart(!next));
            }}
            className={`relative inline-flex h-6 w-11 shrink-0 items-center rounded-full transition-colors ${
              autoStart ? 'bg-amber-500' : 'bg-[var(--bg-track)]'
            }`}
          >
            <span
              className={`inline-block h-4 w-4 transform rounded-full bg-white transition-transform ${
                autoStart ? 'translate-x-6' : 'translate-x-1'
              }`}
            />
          </button>
        </div>
      </div>

      {/* SSD Cache & Thresholds */}
      <div className="space-y-5 rounded-xl border border-[var(--border-hairline)] bg-[var(--bg-surface)] p-5">
        <h2 className="text-sm font-medium text-[var(--text-primary)]">
          {t(draft.language, 'set.storage')}
        </h2>

        <div className="grid gap-4 md:grid-cols-2">
          <div>
            <label className="block text-xs font-medium text-[var(--text-secondary)]">SSD cache directory</label>
            <input
              type="text"
              value={draft.ssdCachePath}
              onChange={(e) => setDraft({ ...draft, ssdCachePath: e.target.value })}
              className="mt-1.5 h-9 w-full rounded-lg border border-[var(--border-input)] bg-[var(--bg-input)] px-3 font-mono text-sm text-[var(--text-primary)] focus:outline-none"
            />
          </div>

          <div>
            <label className="block font-mono text-xs font-medium tabular-nums text-[var(--text-secondary)]">
              Minimum file size threshold ({draft.minFileSizeMb} MB)
            </label>
            <input
              type="number"
              min={10}
              max={2048}
              value={draft.minFileSizeMb}
              onChange={(e) =>
                setDraft({ ...draft, minFileSizeMb: Math.max(10, Number(e.target.value)) })
              }
              className="mt-1.5 h-9 w-full rounded-lg border border-[var(--border-input)] bg-[var(--bg-input)] px-3 font-mono text-sm tabular-nums text-[var(--text-primary)] focus:outline-none"
            />
          </div>
        </div>

        <div>
          <div className="flex justify-between text-xs font-medium text-[var(--text-secondary)]">
            <span>Max SSD cache quota</span>
            <span className="font-mono tabular-nums text-[var(--accent-amber-text)]">
              Used {formatBytes(ssdUsedBytes)} / {draft.maxQuotaGb} GB (
              {draft.maxQuotaGb > 0
                ? Math.min(100, Math.round((ssdUsedBytes / (draft.maxQuotaGb * 1024 ** 3)) * 100))
                : 0}
              %)
            </span>
          </div>
          <input
            type="range"
            min={10}
            max={500}
            step={5}
            value={draft.maxQuotaGb}
            onChange={(e) => setDraft({ ...draft, maxQuotaGb: Number(e.target.value) })}
            className="mt-2 w-full accent-amber-500"
          />
          <p className="mt-1 text-xs text-[var(--text-muted)]">
            Per-game subfolders are stored under {draft.ssdCachePath}\&lt;Game&gt;. Copying stops automatically if the SSD drive has &lt; 15 GB free space.
          </p>
        </div>

        <div className="flex flex-col gap-4 border-t border-[var(--border-subtle)] pt-4 sm:flex-row sm:items-center sm:justify-between">
          <div>
            <div className="text-sm font-medium text-[var(--text-primary)]">
              Auto-copy HDD games to SSD Cache on exit
            </div>
            <p className="mt-0.5 text-xs text-[var(--text-secondary)]">
              Detect games running from HDD, track Last Played, and copy heavy assets to SSD Cache after the game closes
            </p>
          </div>
          <button
            type="button"
            role="switch"
            aria-checked={draft.autoBoostOnExit}
            aria-label="Auto-copy HDD games to SSD Cache on exit"
            onClick={() => setDraft({ ...draft, autoBoostOnExit: !draft.autoBoostOnExit })}
            className={`relative inline-flex h-6 w-11 shrink-0 items-center rounded-full transition-colors ${
              draft.autoBoostOnExit ? 'bg-amber-500' : 'bg-[var(--bg-track)]'
            }`}
          >
            <span
              className={`inline-block h-4 w-4 transform rounded-full bg-white transition-transform ${
                draft.autoBoostOnExit ? 'translate-x-6' : 'translate-x-1'
              }`}
            />
          </button>
        </div>

        <div className="flex flex-col gap-4 border-t border-[var(--border-subtle)] pt-4 sm:flex-row sm:items-center sm:justify-between">
          <div>
            <div className="text-sm font-medium text-[var(--text-primary)]">
              Auto-watcher and LRU cooldown
            </div>
            <p className="mt-0.5 text-xs text-[var(--text-secondary)]">
              Keep cached files on SSD after game exit until cooldown expires (default 72 hrs / 3 days) to reduce TBW wear
            </p>
          </div>
          <div className="flex items-center gap-3">
            <input
              type="number"
              min={1}
              max={336}
              value={draft.lruCooldownHours}
              onChange={(e) =>
                setDraft({ ...draft, lruCooldownHours: Math.max(1, Number(e.target.value)) })
              }
              className="h-8 w-20 rounded-lg border border-[var(--border-input)] bg-[var(--bg-input)] px-2.5 font-mono text-sm tabular-nums text-[var(--text-primary)] focus:outline-none"
            />
            <span className="text-xs text-[var(--text-muted)]">hrs</span>
            <button
              type="button"
              role="switch"
              aria-checked={draft.autoWatcherEnabled}
              aria-label="Enable auto-watcher"
              onClick={() => setDraft({ ...draft, autoWatcherEnabled: !draft.autoWatcherEnabled })}
              className={`relative inline-flex h-6 w-11 items-center rounded-full transition-colors ${
                draft.autoWatcherEnabled ? 'bg-amber-500' : 'bg-[var(--bg-track)]'
              }`}
            >
              <span
                className={`inline-block h-4 w-4 transform rounded-full bg-white transition-transform ${
                  draft.autoWatcherEnabled ? 'translate-x-6' : 'translate-x-1'
                }`}
              />
            </button>
          </div>
        </div>

        <div className="rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-canvas)] p-3 text-xs text-[var(--text-secondary)]">
          <span className="font-medium text-[var(--text-primary)]">SSD lifespan note:</span>{' '}
          Reading game files on SSD causes virtually zero wear, while repeatedly boosting and evicting
          the same files consumes TBW. Keep LRU cooldown at <span className="font-mono text-[var(--text-primary)]">48h+</span>{' '}
          (avoid setting below 24h) to minimize SSD write wear.
          {draft.lruCooldownHours < 24 && (
            <span className="mt-1 block font-mono text-[var(--accent-amber-text)]">
              Warning: Cooldown under 24h increases SSD write amplification.
            </span>
          )}
        </div>
      </div>

      {/* Whitelist / Blacklist Editor */}
      <div className="space-y-4 rounded-xl border border-[var(--border-hairline)] bg-[var(--bg-surface)] p-5">
        <h2 className="text-sm font-medium text-[var(--text-primary)]">Whitelist and blacklist filters</h2>

        <div>
          <label className="block text-xs font-medium text-emerald-500">
            Whitelist extensions (boostable heavy assets)
          </label>
          <textarea
            rows={2}
            value={whitelistInput}
            onChange={(e) => setWhitelistInput(e.target.value)}
            className="mt-1.5 w-full rounded-lg border border-[var(--border-input)] bg-[var(--bg-input)] p-2.5 font-mono text-xs text-[var(--text-primary)] focus:outline-none"
          />
        </div>

        <div className="grid gap-4 md:grid-cols-2">
          <div>
            <label className="block text-xs font-medium text-rose-500">
              Blacklist extensions (never move or compress)
            </label>
            <textarea
              rows={2}
              value={blacklistExtInput}
              onChange={(e) => setBlacklistExtInput(e.target.value)}
              className="mt-1.5 w-full rounded-lg border border-[var(--border-input)] bg-[var(--bg-input)] p-2.5 font-mono text-xs text-[var(--text-primary)] focus:outline-none"
            />
          </div>

          <div>
            <label className="block text-xs font-medium text-rose-500">
              Protected directories (Anti-Cheat / Engine)
            </label>
            <textarea
              rows={2}
              value={blacklistDirInput}
              onChange={(e) => setBlacklistDirInput(e.target.value)}
              className="mt-1.5 w-full rounded-lg border border-[var(--border-input)] bg-[var(--bg-input)] p-2.5 font-mono text-xs text-[var(--text-primary)] focus:outline-none"
            />
          </div>
        </div>
      </div>

      {/* Optional AI Assistant (BYOK) */}
      <div className="space-y-4 rounded-xl border border-[var(--border-hairline)] bg-[var(--bg-surface)] p-5">
        <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
          <div className="flex items-center gap-3">
            <KeyRound className="h-4 w-4 shrink-0 text-[var(--text-secondary)]" strokeWidth={1.5} />
            <div>
              <h2 className="text-sm font-medium text-[var(--text-primary)]">
                Optional AI assistant (BYOK — Gemini API)
              </h2>
              <p className="mt-0.5 text-xs text-[var(--text-secondary)]">
                Disabled by default so core tiering, compression, and recovery run 100% offline
              </p>
            </div>
          </div>

          <button
            type="button"
            role="switch"
            aria-checked={draft.aiEnabled}
            aria-label="Enable optional AI assistant"
            onClick={() => setDraft({ ...draft, aiEnabled: !draft.aiEnabled })}
            className={`relative inline-flex h-6 w-11 items-center rounded-full transition-colors ${
              draft.aiEnabled ? 'bg-amber-500' : 'bg-[var(--bg-track)]'
            }`}
          >
            <span
              className={`inline-block h-4 w-4 transform rounded-full bg-white transition-transform ${
                draft.aiEnabled ? 'translate-x-6' : 'translate-x-1'
              }`}
            />
          </button>
        </div>

        <div>
          <label className="block text-xs font-medium text-[var(--text-secondary)]">
            {backend.isTauri()
              ? 'Local GEMINI_API_KEY (encrypted with Windows DPAPI per-user)'
              : 'Local GEMINI_API_KEY (stored only in device localStorage)'}
          </label>
          <div className="mt-1.5 flex gap-2">
            <input
              type={showKey ? 'text' : 'password'}
              value={draft.geminiApiKey}
              onChange={(e) => setDraft({ ...draft, geminiApiKey: e.target.value })}
              placeholder="AIza..."
              className="h-9 flex-1 rounded-lg border border-[var(--border-input)] bg-[var(--bg-input)] px-3 font-mono text-sm text-[var(--text-primary)] focus:outline-none"
            />
            <button
              type="button"
              onClick={() => setShowKey(!showKey)}
              aria-label={showKey ? 'Hide API key' : 'Show API key'}
              className="flex h-9 w-9 items-center justify-center rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-raised)] text-[var(--text-secondary)] transition-colors hover:text-[var(--text-primary)]"
            >
              {showKey ? (
                <EyeOff className="h-4 w-4" strokeWidth={1.5} />
              ) : (
                <Eye className="h-4 w-4" strokeWidth={1.5} />
              )}
            </button>
          </div>
        </div>

        <div className="flex items-start gap-2.5 rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-canvas)] p-3 text-xs text-[var(--text-secondary)]">
          <Shield className="mt-0.5 h-4 w-4 shrink-0 text-emerald-500" strokeWidth={1.5} />
          <div>
            <span className="font-medium text-[var(--text-primary)]">Privacy sanitization:</span> When enabled,{' '}
            <code className="font-mono text-[var(--text-primary)]">sanitizeDirectoryTree</code> masks OS
            usernames (<code className="font-mono text-[var(--text-primary)]">C:\Users\***</code>), strips
            absolute roots, caps depth/payload, and sends only relative paths, extensions, and file
            sizes with <code className="font-mono text-[var(--text-primary)]">store: false</code>.
          </div>
        </div>
      </div>
    </div>
  );
}
