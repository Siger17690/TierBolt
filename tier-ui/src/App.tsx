import { useCallback, useEffect, useRef, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import {
  LayoutDashboard,
  FolderKanban,
  MemoryStick,
  Settings,
  Zap,
  RefreshCw,
  AlertCircle,
  X,
  Sun,
  Moon,
  Monitor,
} from 'lucide-react';
import {
  addIgnoredRoot,
  appendActivityLog,
  applyFontSize,
  applyTheme,
  backend,
  clearActivityLog,
  formatBytes,
  loadActivityLog,
  loadSettings,
  removeIgnoredRoot,
  saveSettings,
  type ActivityLogItem,
  type AppSettings,
  type CompressionAlgo,
  type DashboardStats,
  type GameActivityEvent,
  type GameAutoAddedEvent,
  type PostGameNotification,
  type ProjectItem,
  type RamDiskStatus,
  type RecoveryStatus,
  type RuntimeInfo,
  type ShaderCacheEntry,
  type StorageDriveInfo,
  type ThemeMode,
  type TransferProgress,
} from './lib/backend';
import { DashboardView } from './components/DashboardView';
import { LibraryView } from './components/LibraryView';
import { RamDiskView } from './components/RamDiskView';
import { SettingsView } from './components/SettingsView';
import { t } from './lib/i18n';

type TabId = 'dashboard' | 'library' | 'ramdisk' | 'settings';

const ACTIVE_TAB_KEY = 'tierbolt.ui.activeTab.v1';
const TELEMETRY_CACHE_KEY = 'tierbolt.ui.telemetryCache.v1';

interface TelemetryCache {
  stats: DashboardStats | null;
  projects: ProjectItem[];
  ramDisk: RamDiskStatus | null;
  recovery: RecoveryStatus | null;
  runtimeInfo: RuntimeInfo | null;
  drives: StorageDriveInfo[];
}

function loadInitialTab(): TabId {
  try {
    const saved = localStorage.getItem(ACTIVE_TAB_KEY);
    if (saved === 'dashboard' || saved === 'library' || saved === 'ramdisk' || saved === 'settings') {
      return saved;
    }
  } catch {
    // ignore storage access error
  }
  return 'dashboard';
}

function loadTelemetryCache(): TelemetryCache {
  try {
    const raw = localStorage.getItem(TELEMETRY_CACHE_KEY);
    if (raw) {
      const parsed = JSON.parse(raw) as Partial<TelemetryCache>;
      return {
        stats: parsed.stats ?? null,
        projects: Array.isArray(parsed.projects)
          ? parsed.projects.map((p) => ({ ...p, is_playing: false }))
          : [],
        ramDisk: parsed.ramDisk ?? null,
        recovery: parsed.recovery ?? null,
        runtimeInfo: parsed.runtimeInfo ?? null,
        drives: Array.isArray(parsed.drives) ? parsed.drives : [],
      };
    }
  } catch {
    // ignore corrupt cache
  }
  return {
    stats: null,
    projects: [],
    ramDisk: null,
    recovery: null,
    runtimeInfo: null,
    drives: [],
  };
}

export interface PrewarmedGameEntry {
  projectId: string;
  projectName: string;
  filesWarmed: number;
  bytesWarmed: number;
  availableRamBeforeBytes: number;
  warmedAt: number;
}

const PREWARMED_STORAGE_KEY = 'tierbolt.ui.prewarmedGames.v1';

function loadPrewarmedGames(): PrewarmedGameEntry[] {
  try {
    const raw = sessionStorage.getItem(PREWARMED_STORAGE_KEY);
    if (raw) return JSON.parse(raw) as PrewarmedGameEntry[];
  } catch {
    // ignore corrupt session cache
  }
  return [];
}

export default function App() {
  const [initialCache] = useState<TelemetryCache>(() => loadTelemetryCache());
  const [activeTab, setActiveTab] = useState<TabId>(() => loadInitialTab());
  const [settings, setSettings] = useState<AppSettings>(() => loadSettings());
  const [stats, setStats] = useState<DashboardStats | null>(initialCache.stats);
  const [projects, setProjects] = useState<ProjectItem[]>(initialCache.projects);
  const [ramDisk, setRamDisk] = useState<RamDiskStatus | null>(initialCache.ramDisk);
  const [recovery, setRecovery] = useState<RecoveryStatus | null>(initialCache.recovery);
  const [runtimeInfo, setRuntimeInfo] = useState<RuntimeInfo | null>(initialCache.runtimeInfo);
  const [drives, setDrives] = useState<StorageDriveInfo[]>(initialCache.drives);
  const [shaderCache, setShaderCache] = useState<ShaderCacheEntry[]>([]);
  const [busyProjectId, setBusyProjectId] = useState<string | null>(null);
  const [cancellingProjectId, setCancellingProjectId] = useState<string | null>(null);
  const [selectedLibraryProjectId, setSelectedLibraryProjectId] = useState<string | null>(null);
  const [hydrated, setHydrated] = useState<boolean>(() => !backend.isTauri());
  const [transferProgress, setTransferProgress] = useState<TransferProgress | null>(null);
  const [postGameNotice, setPostGameNotice] = useState<PostGameNotification | null>(null);
  const [closeModalOpen, setCloseModalOpen] = useState(false);
  const [activityLog, setActivityLog] = useState<ActivityLogItem[]>(() => loadActivityLog());
  const [prewarmedGames, setPrewarmedGames] = useState<PrewarmedGameEntry[]>(() =>
    loadPrewarmedGames(),
  );
  const [errorMessage, setErrorMessage] = useState<string | null>(null);

  const handleAppendActivity = useCallback(
    (entry: Omit<ActivityLogItem, 'id' | 'timestamp'>) => {
      setActivityLog(appendActivityLog(entry));
    },
    [],
  );

  const handleClearActivity = useCallback(() => {
    setActivityLog(clearActivityLog());
  }, []);

  useEffect(() => {
    try {
      localStorage.setItem(ACTIVE_TAB_KEY, activeTab);
    } catch {
      // ignore
    }
  }, [activeTab]);

  useEffect(() => {
    try {
      const snapshot: TelemetryCache = {
        stats,
        projects,
        ramDisk,
        recovery,
        runtimeInfo,
        drives,
      };
      localStorage.setItem(TELEMETRY_CACHE_KEY, JSON.stringify(snapshot));
    } catch {
      // ignore
    }
  }, [stats, projects, ramDisk, recovery, runtimeInfo, drives]);

  useEffect(() => {
    applyFontSize(settings.fontSize);
  }, [settings.fontSize]);

  useEffect(() => {
    applyTheme(settings.theme);
    if (settings.theme !== 'system' || !window.matchMedia) return;
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    const onChange = () => applyTheme('system');
    mq.addEventListener('change', onChange);
    return () => mq.removeEventListener('change', onChange);
  }, [settings.theme]);

  const cycleTheme = () => {
    const order: ThemeMode[] = ['system', 'dark', 'light'];
    const nextTheme = order[(order.indexOf(settings.theme) + 1) % order.length];
    const next = { ...settings, theme: nextTheme };
    saveSettings(next);
    setSettings(next);
  };

  const mergeLivePlaying = useCallback((prev: ProjectItem[], next: ProjectItem[]): ProjectItem[] => {
    const playingIds = new Set(prev.filter((p) => p.is_playing).map((p) => p.id));
    return next.map((p) => ({ ...p, is_playing: playingIds.has(p.id) }));
  }, []);

  const refreshAll = useCallback(async () => {
    const results = await Promise.allSettled([
      backend.getDashboardStats(),
      backend.getProjects(),
      backend.getRamDiskStatus(),
      backend.getRecoveryStatus(),
      backend.getRuntimeInfo(),
      backend.getStorageDrives(),
      backend.getShaderCacheHealth(),
    ]);
    if (results[0].status === 'fulfilled') setStats(results[0].value);
    if (results[1].status === 'fulfilled') {
      const nextProjects = results[1].value;
      setProjects((prev) => mergeLivePlaying(prev, nextProjects));
    }
    if (results[2].status === 'fulfilled') setRamDisk(results[2].value);
    if (results[3].status === 'fulfilled') setRecovery(results[3].value);
    if (results[4].status === 'fulfilled') setRuntimeInfo(results[4].value);
    if (results[5].status === 'fulfilled') setDrives(results[5].value);
    if (results[6].status === 'fulfilled') setShaderCache(results[6].value);

    const firstRejected = results.find((r): r is PromiseRejectedResult => r.status === 'rejected');
    if (firstRejected) {
      const err = firstRejected.reason;
      setErrorMessage(err instanceof Error ? err.message : String(err));
    }
  }, []);

  const lastTabRefreshRef = useRef<Record<string, number>>({});

  const refreshForTab = useCallback(async (tab: TabId, force = false) => {
    const now = Date.now();
    const last = lastTabRefreshRef.current[tab] ?? 0;
    if (!force && now - last < 15_000) {
      return;
    }
    lastTabRefreshRef.current[tab] = now;
    try {
      if (tab === 'dashboard') {
        const [nextStats, nextProjects, nextRecovery, nextRuntime, nextDrives, nextShaders] = await Promise.all([
          backend.getDashboardStats(),
          backend.getProjects(),
          backend.getRecoveryStatus(),
          backend.getRuntimeInfo(),
          backend.getStorageDrives(),
          backend.getShaderCacheHealth(),
        ]);
        setStats(nextStats);
        setProjects((prev) => mergeLivePlaying(prev, nextProjects));
        setRecovery(nextRecovery);
        setRuntimeInfo(nextRuntime);
        setDrives(nextDrives);
        setShaderCache(nextShaders);
      } else if (tab === 'library') {
        const [nextProjects, nextRuntime] = await Promise.all([
          backend.getProjects(),
          backend.getRuntimeInfo(),
        ]);
        setProjects((prev) => mergeLivePlaying(prev, nextProjects));
        setRuntimeInfo(nextRuntime);
      } else if (tab === 'ramdisk') {
        const [nextRam, nextRuntime] = await Promise.all([
          backend.getRamDiskStatus(),
          backend.getRuntimeInfo(),
        ]);
        setRamDisk(nextRam);
        setRuntimeInfo(nextRuntime);
      }
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : String(err));
    }
  }, []);

  useEffect(() => {
    void (async () => {
      const hydratedData = await backend.hydrateFromDisk();
      setProjects(hydratedData.projects);
      setSettings(hydratedData.settings);
      setActivityLog(hydratedData.activityLog);
      setHydrated(true);
      await refreshForTab(activeTab, true);
    })();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    if (!hydrated) return;
    void refreshForTab(activeTab);
  }, [activeTab, refreshForTab, hydrated]);

  useEffect(() => {
    if (!hydrated) return;
    void backend.syncWatcherState(projects, settings, drives);
  }, [projects, settings, drives, hydrated]);

  useEffect(() => {
    if (!backend.isTauri()) return;
    let cancelled = false;
    const unlisteners: Array<() => void> = [];

    const register = <T,>(eventName: string, handler: (payload: T) => void) => {
      void listen<T>(eventName, (event) => {
        if (!cancelled) handler(event.payload);
      }).then((fn) => {
        if (cancelled) {
          fn();
        } else {
          unlisteners.push(fn);
        }
      });
    };

    register<TransferProgress>('transfer-progress', (payload) => {
      setTransferProgress(payload);
    });

    register<null>('close-requested', () => {
      setCloseModalOpen(true);
    });

    register<GameActivityEvent>('game-activity', ({ project_id, status, last_played_at }) => {
      setProjects((prev) =>
        prev.map((p) =>
          p.id === project_id
            ? {
                ...p,
                is_playing: status === 'playing',
                last_played_at,
                last_accessed: last_played_at,
              }
            : p,
        ),
      );
    });

    register<{ project_id: string; project_name: string; root_path: string }>(
      'auto-boost-started',
      (payload) => {
        setBusyProjectId(payload.project_id);
        handleAppendActivity({
          action: 'copy_ssd',
          title: `Auto-copying to SSD Cache · ${payload.project_name}`,
          detail: `${payload.root_path} (started after game exit)`,
        });
      },
    );

    register<{ project_id: string; project_name: string; error: string }>(
      'auto-boost-failed',
      (payload) => {
        setBusyProjectId((prev) => (prev === payload.project_id ? null : prev));
        setCancellingProjectId((prev) => (prev === payload.project_id ? null : prev));
        setTransferProgress(null);
        setErrorMessage(
          payload.error.includes('448') || payload.error.includes('untrusted mount point')
            ? settings.language === 'th'
              ? `Windows บล็อกการเข้าถึง Symlink ของ ${payload.project_name} (os error 448) — กรุณาเปิด TierBolt ด้วยสิทธิ์เดียวกับโฟลเดอร์เกม หรือใช้ "อุ่นไฟล์เข้า RAM" / "บีบอัด XPRESS8K" แทน`
              : `Windows blocked symlink traversal for ${payload.project_name} (os error 448) — run TierBolt with matching privileges or use Pre-warm RAM / XPRESS8K instead`
            : `Auto-copy failed for ${payload.project_name}: ${payload.error}`,
        );
        handleAppendActivity({
          action: 'copy_ssd',
          title: `Auto-copy failed · ${payload.project_name}`,
          detail: payload.error,
        });
      },
    );

    register<PostGameNotification>('post-game-notification', (payload) => {
      setBusyProjectId((prev) => (prev === payload.project_id ? null : prev));
      setCancellingProjectId((prev) => (prev === payload.project_id ? null : prev));
      setTransferProgress(null);
      setPostGameNotice(payload);
      setProjects((prev) =>
        prev.map((p) => {
          if (p.id !== payload.project_id) return p;
          const updatedProj: ProjectItem = {
            ...p,
            status: payload.copied_bytes > 0 ? 'BoostedOnSsd' : p.status,
            tiered_size_bytes: payload.copied_bytes,
            boost_coverage_pct: payload.coverage_pct,
            cache_status: 'healthy',
            is_playing: false,
          };
          void backend.addProject(updatedProj);
          return updatedProj;
        }),
      );
      handleAppendActivity({
        action: 'copy_ssd',
        title: `Auto-copy to SSD Cache · ${payload.project_name}`,
        detail: `${formatBytes(payload.copied_bytes)} / ${formatBytes(payload.total_candidate_bytes)} (${payload.coverage_pct.toFixed(0)}%)`,
      });
      void refreshAll();
    });

    register<GameAutoAddedEvent>('game-auto-added', (payload) => {
      const newProj: ProjectItem = {
        id: payload.id,
        name: payload.name,
        root_path: payload.root_path,
        total_size_bytes: payload.total_size_bytes,
        tiered_size_bytes: 0,
        asset_count: payload.asset_count,
        status: 'OnHdd',
        last_accessed: payload.last_played_at,
        last_played_at: payload.last_played_at,
        is_playing: true,
        category: 'game',
      };
      setProjects((prev) => {
        if (prev.some((p) => p.root_path.toLowerCase() === payload.root_path.toLowerCase())) {
          return prev;
        }
        const next = [newProj, ...prev];
        void backend.addProject(newProj);
        return next;
      });
      handleAppendActivity({
        action: 'copy_ssd',
        title: `Auto-detected HDD game · ${payload.name}`,
        detail: `${payload.root_path} (${payload.asset_count} assets · ${formatBytes(payload.total_size_bytes)})`,
      });
    });

    return () => {
      cancelled = true;
      for (const fn of unlisteners) fn();
    };
  }, [refreshAll, handleAppendActivity]);

  const handleBoostProject = async (id: string) => {
    setBusyProjectId(id);
    setErrorMessage(null);
    try {
      const updated = await backend.boostProject(id);
      const proj = updated.find((p) => p.id === id);
      if (proj) {
        handleAppendActivity({
          action: 'copy_ssd',
          title: `Copy to SSD Cache · ${proj.name}`,
          detail: `${formatBytes(proj.tiered_size_bytes)} cached (${(proj.boost_coverage_pct ?? 100).toFixed(0)}%)`,
        });
      }
      setProjects(updated);
      setStats(await backend.getDashboardStats());
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyProjectId(null);
      setCancellingProjectId(null);
      setTransferProgress(null);
    }
  };

  const handleCancelProjectOperation = async (id: string) => {
    const proj = projects.find((p) => p.id === id);
    if (!proj) return;
    setCancellingProjectId(id);
    try {
      await backend.cancelProjectOperation(proj.root_path);
      handleAppendActivity({
        action: 'copy_ssd',
        title: `Cancelling operation · ${proj.name}`,
        detail: 'Waiting for current file transfer or compression step to stop safely',
      });
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : String(err));
      setCancellingProjectId(null);
    }
  };

  const handleRestoreProject = async (id: string) => {
    setBusyProjectId(id);
    setErrorMessage(null);
    try {
      const updated = await backend.restoreProject(id);
      const proj = updated.find((p) => p.id === id);
      if (proj) {
        handleAppendActivity({
          action: 'restore_hdd',
          title: `Restore to HDD · ${proj.name}`,
          detail: 'Removed SSD cache copy and restored original HDD files',
        });
      }
      setProjects(updated);
      setStats(await backend.getDashboardStats());
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyProjectId(null);
      setCancellingProjectId(null);
      setTransferProgress(null);
    }
  };

  const handleCompressProject = async (id: string, algo: CompressionAlgo) => {
    setBusyProjectId(id);
    setErrorMessage(null);
    try {
      const updated = await backend.compressProject(id, algo);
      const proj = updated.find((p) => p.id === id);
      if (proj) {
        handleAppendActivity({
          action: 'compress',
          title: `Compress (${algo.toUpperCase()}) · ${proj.name}`,
          detail: `Estimated HDD savings ~${formatBytes(proj.compression_saved_bytes ?? 0)}`,
        });
      }
      setProjects(updated);
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyProjectId(null);
      setCancellingProjectId(null);
      setTransferProgress(null);
    }
  };

  const handleAddProject = async (project: ProjectItem) => {
    removeIgnoredRoot(project.root_path);
    const updated = await backend.addProject(project);
    setProjects(updated);
    setStats(await backend.getDashboardStats());
  };

  const handleRemoveProject = async (id: string) => {
    const existing = projects.find((p) => p.id === id);
    if (existing) {
      addIgnoredRoot(existing.root_path);
    }
    const updated = await backend.removeProject(id);
    setProjects(updated);
    setStats(await backend.getDashboardStats());
  };

  const handleTogglePinProject = async (id: string) => {
    const updated = await backend.togglePinProject(id);
    setProjects(updated);
  };

  const handleToggleAutoBoostProject = async (id: string) => {
    const updated = await backend.toggleAutoBoostProject(id);
    setProjects(updated);
  };

  const handleSyncProjectDiskState = useCallback(
    (id: string, ssdBytes: number, totalBytes: number, assetCount: number) => {
      const updated = backend.syncProjectDiskState(id, ssdBytes, totalBytes, assetCount);
      setProjects((prev) => mergeLivePlaying(prev, updated));
    },
    [mergeLivePlaying],
  );

  const handleUpdateProjectThreshold = async (id: string, minFileSizeMb: number) => {
    setBusyProjectId(id);
    setErrorMessage(null);
    try {
      const updated = await backend.updateProjectThreshold(id, minFileSizeMb);
      setProjects(updated);
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyProjectId(null);
      setCancellingProjectId(null);
      setTransferProgress(null);
    }
  };

  const handlePrewarmProject = async (id: string) => {
    setBusyProjectId(id);
    setErrorMessage(null);
    try {
      const res = await backend.prewarmProjectToRam(id);
      const proj = projects.find((p) => p.id === id);
      const entry: PrewarmedGameEntry = {
        projectId: id,
        projectName: proj?.name ?? 'Game',
        filesWarmed: res.files_warmed,
        bytesWarmed: res.bytes_warmed,
        availableRamBeforeBytes: res.available_ram_before_bytes,
        warmedAt: Math.floor(Date.now() / 1000),
      };
      setPrewarmedGames((prev) => {
        const next = [entry, ...prev.filter((item) => item.projectId !== id)];
        try {
          sessionStorage.setItem(PREWARMED_STORAGE_KEY, JSON.stringify(next));
        } catch {
          // ignore
        }
        return next;
      });
      const shaderCount = res.shader_files_warmed ?? 0;
      const shaderNote =
        shaderCount > 0
          ? settings.language === 'th'
            ? ` (รวม Shader Cache ${shaderCount} ไฟล์ · ${formatBytes(res.shader_bytes_warmed ?? 0)})`
            : ` (incl. ${shaderCount} shader cache files · ${formatBytes(res.shader_bytes_warmed ?? 0)})`
          : '';
      handleAppendActivity({
        action: 'copy_ssd',
        title: `Pre-warm to RAM · ${proj?.name ?? 'Game'}`,
        detail: `Warmed ${formatBytes(res.bytes_warmed)} (${res.files_warmed} files)${shaderNote} · ${formatBytes(res.available_ram_before_bytes)} RAM free`,
      });
      return res;
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : String(err));
      return null;
    } finally {
      setBusyProjectId(null);
      setCancellingProjectId(null);
      setTransferProgress(null);
    }
  };

  const handleSaveSettings = (next: AppSettings) => {
    saveSettings(next);
    setSettings(next);
    void refreshAll();
  };

  const handleRescanDrives = async () => {
    try {
      const nextDrives = await backend.getStorageDrives(true);
      setDrives(nextDrives);
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : String(err));
    }
  };

  const navItems: { id: TabId; label: string; icon: typeof LayoutDashboard }[] = [
    { id: 'dashboard', label: t(settings.language, 'nav.dashboard'), icon: LayoutDashboard },
    { id: 'library', label: t(settings.language, 'nav.library'), icon: FolderKanban },
    { id: 'ramdisk', label: t(settings.language, 'nav.ramdisk'), icon: MemoryStick },
    { id: 'settings', label: t(settings.language, 'nav.settings'), icon: Settings },
  ];

  const isTauri = backend.isTauri();
  const isByokActive = settings.aiEnabled && Boolean(settings.geminiApiKey);

  return (
    <div className="flex h-screen overflow-hidden bg-[var(--bg-canvas)] text-[var(--text-primary)]">
      {/* Sidebar */}
      <aside className="flex h-screen w-64 shrink-0 flex-col overflow-y-auto border-r border-[var(--border-hairline)] bg-[var(--bg-sidebar)] p-4">
        <div className="flex items-center gap-3 px-2 py-2">
          <div className="flex h-8 w-8 items-center justify-center rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[var(--accent-amber-text)]">
            <Zap className="h-4 w-4" strokeWidth={1.5} />
          </div>
          <div>
            <div className="text-sm font-medium text-[var(--text-primary)]">TierBolt</div>
            <div className="text-xs text-[var(--text-muted)]">
              {t(settings.language, 'sidebar.subtitle')}
            </div>
          </div>
        </div>

        <nav className="mt-6 flex-1 space-y-1">
          {navItems.map((item) => {
            const Icon = item.icon;
            const active = activeTab === item.id;
            return (
              <button
                key={item.id}
                onClick={() => setActiveTab(item.id)}
                className={`flex h-9 w-full items-center gap-3 rounded-lg px-3 text-sm transition-colors focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-[var(--border-input)] ${
                  active
                    ? 'border border-[var(--border-hairline)] bg-[var(--bg-active)] font-medium text-[var(--text-primary)]'
                    : 'border border-transparent text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]'
                }`}
              >
                <Icon
                  className={`h-4 w-4 shrink-0 ${active ? 'text-[var(--text-primary)]' : 'text-[var(--text-muted)]'}`}
                  strokeWidth={1.5}
                />
                <span>{item.label}</span>
              </button>
            );
          })}
        </nav>

        <div className="mt-auto space-y-2 border-t border-[var(--border-hairline)] pt-4 text-xs">
          <div className="flex items-center justify-between px-2 text-[var(--text-muted)]">
            <span>{t(settings.language, 'sidebar.runtime')}</span>
            <span className="flex items-center gap-2 font-mono text-[var(--text-secondary)]">
              <span
                className={`h-1.5 w-1.5 rounded-full ${isTauri ? 'bg-emerald-500' : 'bg-amber-500'}`}
              />
              {isTauri
                ? `${runtimeInfo?.mode === 'portable' ? 'Portable' : 'Installed'}${runtimeInfo?.service_connected ? ' · IPC' : ''}`
                : 'Browser mock'}
            </span>
          </div>
          <div className="flex items-center justify-between px-2 text-[var(--text-muted)]">
            <span>{t(settings.language, 'sidebar.aiMode')}</span>
            <span className="flex items-center gap-2 font-mono text-[var(--text-secondary)]">
              <span
                className={`h-1.5 w-1.5 rounded-full ${isByokActive ? 'bg-emerald-500' : 'bg-[var(--text-muted)]'}`}
              />
              {isByokActive ? 'BYOK Gemini' : 'Offline rules'}
            </span>
          </div>
          <div className="flex items-center justify-between px-2 text-[var(--text-muted)]">
            <span>{t(settings.language, 'sidebar.theme')}</span>
            <button
              onClick={cycleTheme}
              className="inline-flex items-center gap-1.5 rounded-md border border-[var(--border-hairline)] bg-[var(--bg-surface)] px-2 py-0.5 font-mono text-xs text-[var(--text-secondary)] transition-colors hover:text-[var(--text-primary)]"
            >
              {settings.theme === 'light' ? (
                <Sun className="h-3 w-3" strokeWidth={1.5} />
              ) : settings.theme === 'dark' ? (
                <Moon className="h-3 w-3" strokeWidth={1.5} />
              ) : (
                <Monitor className="h-3 w-3" strokeWidth={1.5} />
              )}
              {settings.theme}
            </button>
          </div>
          <button
            onClick={() => void refreshAll()}
            className="mt-2 flex h-8 w-full items-center justify-center gap-2 rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-xs font-medium text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]"
          >
            <RefreshCw className="h-3.5 w-3.5" strokeWidth={1.5} />
            {t(settings.language, 'sidebar.refresh')}
          </button>
        </div>
      </aside>

      {/* Main Content */}
      <main className="flex-1 overflow-y-auto p-6 lg:p-8">
        <div className="mx-auto max-w-[1440px]">
          {postGameNotice && (
            <div className="mb-6 flex flex-wrap items-center justify-between gap-3 rounded-xl border border-amber-500/40 bg-[var(--bg-surface)] p-4 text-xs">
              <div className="space-y-1">
                <div className="font-medium text-[var(--text-primary)]">
                  Auto-copy to SSD Cache finished for {postGameNotice.project_name} ({postGameNotice.coverage_pct.toFixed(0)}% · {formatBytes(postGameNotice.copied_bytes)} / {formatBytes(postGameNotice.total_candidate_bytes)})
                </div>
                <div className="text-[var(--text-secondary)]">
                  {postGameNotice.stopped_by_free_space
                    ? 'Paused by 15 GB Windows free-space guardrail on the SSD drive.'
                    : postGameNotice.needs_more_quota
                      ? `SSD cache quota reached. Increase Max SSD cache quota to ~${postGameNotice.recommended_quota_gb} GB for full speed next session.`
                      : 'Heavy assets are now cached on SSD and linked via NTFS Symlink.'}
                </div>
              </div>
              <div className="flex items-center gap-2">
                {postGameNotice.needs_more_quota && (
                  <button
                    onClick={() => {
                      const next = { ...settings, maxQuotaGb: postGameNotice.recommended_quota_gb };
                      saveSettings(next);
                      setSettings(next);
                      setPostGameNotice(null);
                    }}
                    className="h-8 rounded-lg bg-[var(--btn-primary-bg)] px-3 text-xs font-medium text-[var(--btn-primary-text)] transition-colors hover:opacity-90"
                  >
                    Increase quota to {postGameNotice.recommended_quota_gb} GB
                  </button>
                )}
                <button
                  onClick={() => setPostGameNotice(null)}
                  aria-label="Dismiss post-game notice"
                  className="rounded p-1 text-[var(--text-muted)] transition-colors hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]"
                >
                  <X className="h-4 w-4" strokeWidth={1.5} />
                </button>
              </div>
            </div>
          )}

          {errorMessage && (
            <div className="mb-6 flex items-start justify-between gap-3 rounded-xl border border-rose-500/30 bg-[var(--bg-surface)] p-4 text-xs text-rose-500">
              <div className="flex items-start gap-2.5">
                <AlertCircle className="mt-0.5 h-4 w-4 shrink-0" strokeWidth={1.5} />
                <span className="font-mono leading-relaxed">{errorMessage}</span>
              </div>
              <button
                onClick={() => setErrorMessage(null)}
                aria-label="Dismiss error message"
                className="rounded p-1 text-[var(--text-muted)] transition-colors hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]"
              >
                <X className="h-4 w-4" strokeWidth={1.5} />
              </button>
            </div>
          )}

          {activeTab === 'dashboard' && stats && recovery && (
            <DashboardView
              stats={stats}
              drives={drives}
              projects={projects}
              recovery={recovery}
              settings={settings}
              shaderCache={shaderCache}
              activityLog={activityLog}
              prewarmedGames={prewarmedGames}
              onClearPrewarmed={() => {
                setPrewarmedGames([]);
                try {
                  sessionStorage.removeItem(PREWARMED_STORAGE_KEY);
                } catch {
                  // ignore
                }
              }}
              onAppendActivity={handleAppendActivity}
              onClearActivity={handleClearActivity}
              onRestoreProject={handleRestoreProject}
              onRefresh={refreshAll}
              onRescanDrives={handleRescanDrives}
              onOpenProjectDetails={(projectId) => {
                setSelectedLibraryProjectId(projectId);
                setActiveTab('library');
              }}
              busyProjectId={busyProjectId}
            />
          )}

          {activeTab === 'library' && (
            <LibraryView
              projects={projects}
              settings={settings}
              busyProjectId={busyProjectId}
              cancellingProjectId={cancellingProjectId}
              transferProgress={transferProgress}
              initialDetailsProjectId={selectedLibraryProjectId}
              onClearInitialDetailsProject={() => setSelectedLibraryProjectId(null)}
              onBoostProject={handleBoostProject}
              onRestoreProject={handleRestoreProject}
              onCompressProject={handleCompressProject}
              onCancelOperation={handleCancelProjectOperation}
              onAddProject={handleAddProject}
              onRemoveProject={handleRemoveProject}
              onTogglePinProject={handleTogglePinProject}
              onToggleAutoBoostProject={handleToggleAutoBoostProject}
              onSyncProjectDiskState={handleSyncProjectDiskState}
              onUpdateProjectThreshold={handleUpdateProjectThreshold}
              onPrewarmProject={handlePrewarmProject}
              onRefresh={refreshAll}
              onAppendActivity={handleAppendActivity}
            />
          )}

          {activeTab === 'ramdisk' && ramDisk && (
            <RamDiskView
              status={ramDisk}
              language={settings.language}
              onMount={async (mountPoint, sizeMb, targetShaderDir, backupDir) => {
                setErrorMessage(null);
                try {
                  const next = await backend.mountRamDisk({
                    mount_point: mountPoint,
                    size_mb: sizeMb,
                    target_shader_dir: targetShaderDir,
                    backup_dir: backupDir,
                  });
                  setRamDisk(next);
                } catch (err) {
                  setErrorMessage(err instanceof Error ? err.message : String(err));
                }
              }}
              onSync={async (mountPoint, backupDir) => {
                setErrorMessage(null);
                try {
                  const next = await backend.syncRamDisk(mountPoint, backupDir);
                  setRamDisk(next);
                } catch (err) {
                  setErrorMessage(err instanceof Error ? err.message : String(err));
                }
              }}
              onUnmount={async (mountPoint, backupDir) => {
                setErrorMessage(null);
                try {
                  const next = await backend.unmountRamDisk(mountPoint, backupDir);
                  setRamDisk(next);
                } catch (err) {
                  setErrorMessage(err instanceof Error ? err.message : String(err));
                }
              }}
            />
          )}

          {activeTab === 'settings' && (
            <SettingsView
              settings={settings}
              ssdUsedBytes={stats?.ssd_used_bytes ?? 0}
              onSaveSettings={handleSaveSettings}
            />
          )}
        </div>
      </main>

      {/* Close Confirmation Modal */}
      {closeModalOpen && (
        <div
          role="dialog"
          aria-modal="true"
          aria-labelledby="close-dialog-title"
          className="fixed inset-0 z-50 flex items-center justify-center bg-[var(--bg-backdrop)] p-4"
        >
          <div className="w-full max-w-md rounded-2xl border border-[var(--border-input)] bg-[var(--bg-surface)] p-6 shadow-xl">
            <h2 id="close-dialog-title" className="text-base font-medium text-[var(--text-primary)]">
              {t(settings.language, 'close.title')}
            </h2>
            <p className="mt-2 text-xs leading-relaxed text-[var(--text-secondary)]">
              {t(settings.language, 'close.desc')}
            </p>
            <div className="mt-5 flex flex-col gap-2">
              <button
                type="button"
                onClick={() => {
                  setCloseModalOpen(false);
                  void backend.minimizeToTray();
                }}
                className="h-9 w-full rounded-lg bg-[var(--btn-primary-bg)] px-4 text-xs font-medium text-[var(--btn-primary-text)] transition-colors hover:bg-[var(--btn-primary-hover)]"
              >
                {t(settings.language, 'close.tray')}
              </button>
              <button
                type="button"
                onClick={() => {
                  setCloseModalOpen(false);
                  void backend.quitApp();
                }}
                className="h-9 w-full rounded-lg border border-rose-500/40 bg-rose-500/10 px-4 text-xs font-medium text-rose-500 transition-colors hover:bg-rose-500/20"
              >
                {t(settings.language, 'close.quit')}
              </button>
              <button
                type="button"
                onClick={() => setCloseModalOpen(false)}
                className="h-9 w-full rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-4 text-xs font-medium text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]"
              >
                {t(settings.language, 'close.cancel')}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
