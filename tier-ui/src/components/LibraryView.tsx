import { useEffect, useState } from 'react';
import {
  FolderPlus,
  Gamepad2,
  Film,
  Zap,
  RotateCcw,
  Archive,
  ScanSearch,
  ShieldAlert,
  Trash2,
  X,
  Loader2,
  FolderOpen,
  Radar,
  Pin,
  Flame,
  ChevronRight,
} from 'lucide-react';
import { open } from '@tauri-apps/plugin-dialog';
import {
  classifyProjectAssets,
  type AssetClassificationResult,
  type FileEntry,
} from '@tierbolt/tier-ai';
import {
  backend,
  formatBytes,
  formatRelativeTime,
  getAiOptions,
  isCompressedStatus,
  type ActivityLogItem,
  type AppSettings,
  type CompressionAlgo,
  type DiscoveredGame,
  type PrewarmResult,
  type ProjectItem,
  type ScannedAsset,
  type TransferProgress,
} from '../lib/backend';
import { t } from '../lib/i18n';
import { ProjectDetailsModal } from './ProjectDetailsModal';

interface LibraryViewProps {
  projects: ProjectItem[];
  settings: AppSettings;
  busyProjectId: string | null;
  cancellingProjectId?: string | null;
  transferProgress: TransferProgress | null;
  initialDetailsProjectId?: string | null;
  onClearInitialDetailsProject?: () => void;
  onBoostProject: (id: string) => Promise<void>;
  onRestoreProject: (id: string) => Promise<void>;
  onCompressProject: (id: string, algo: CompressionAlgo) => Promise<void>;
  onCancelOperation?: (id: string) => Promise<void>;
  onAddProject: (project: ProjectItem) => Promise<void>;
  onRemoveProject: (id: string) => Promise<void>;
  onTogglePinProject: (id: string) => Promise<void>;
  onToggleAutoBoostProject?: (id: string) => Promise<void>;
  onSyncProjectDiskState?: (id: string, ssdBytes: number, totalBytes: number, assetCount: number) => void;
  onUpdateProjectThreshold: (id: string, minFileSizeMb: number) => Promise<void>;
  onPrewarmProject: (id: string) => Promise<PrewarmResult | null>;
  onRefresh?: () => Promise<void> | void;
  onAppendActivity?: (entry: Omit<ActivityLogItem, 'id' | 'timestamp'>) => void;
}

export function LibraryView({
  projects,
  settings,
  busyProjectId,
  cancellingProjectId,
  transferProgress,
  initialDetailsProjectId,
  onClearInitialDetailsProject,
  onBoostProject,
  onRestoreProject,
  onCompressProject,
  onCancelOperation,
  onAddProject,
  onRemoveProject,
  onTogglePinProject,
  onToggleAutoBoostProject,
  onSyncProjectDiskState,
  onUpdateProjectThreshold,
  onPrewarmProject,
  onRefresh,
  onAppendActivity,
}: LibraryViewProps) {
  const isTh = settings.language === 'th';
  const [detailsProject, setDetailsProject] = useState<ProjectItem | null>(null);

  useEffect(() => {
    if (!initialDetailsProjectId) return;
    const found = projects.find((p) => p.id === initialDetailsProjectId);
    if (found) {
      setDetailsProject(found);
      onClearInitialDetailsProject?.();
    }
  }, [initialDetailsProjectId, projects, onClearInitialDetailsProject]);
  const [modalOpen, setModalOpen] = useState(false);
  const [folderPath, setFolderPath] = useState('D:\\SteamLibrary\\steamapps\\common\\Palworld');
  const [projectName, setProjectName] = useState('');
  const [scanning, setScanning] = useState(false);
  const [scannedAssets, setScannedAssets] = useState<ScannedAsset[] | null>(null);
  const [classification, setClassification] = useState<AssetClassificationResult | null>(null);
  const [scanError, setScanError] = useState<string | null>(null);
  const [discovering, setDiscovering] = useState(false);
  const [discoveredGames, setDiscoveredGames] = useState<DiscoveredGame[] | null>(null);
  const [prewarmNotice, setPrewarmNotice] = useState<string | null>(null);

  const handleDiscoverGames = async () => {
    setDiscovering(true);
    try {
      const found = await backend.discoverInstalledGames();
      setDiscoveredGames(found);
    } finally {
      setDiscovering(false);
    }
  };

  const handleSelectDiscoveredGame = async (game: DiscoveredGame) => {
    setFolderPath(game.root_path);
    setProjectName(game.name);
    setScannedAssets(null);
    setClassification(null);
    setScanError(null);
    setModalOpen(true);
  };

  const handleBrowseFolder = async () => {
    if (!backend.isTauri()) return;
    const selected = await open({
      directory: true,
      multiple: false,
      title: 'Select Game or Video Project Folder',
    });
    if (typeof selected === 'string' && selected.trim()) {
      setFolderPath(selected);
      setScanError(null);
    }
  };

  const handleScanAndClassify = async () => {
    if (!folderPath.trim()) return;
    setScanning(true);
    setScanError(null);
    try {
      const assets = await backend.scanFolder(folderPath.trim());
      setScannedAssets(assets);

      const entries: FileEntry[] = assets.map((a) => ({
        path: a.path,
        sizeBytes: a.size_bytes,
        isDirectory: false,
      }));
      if (!backend.isTauri()) {
        entries.push(
          { path: `${folderPath.trim()}\\EasyAntiCheat\\EasyAntiCheat_EOS.exe`, sizeBytes: 4_200_000 },
          { path: `${folderPath.trim()}\\Engine\\Binaries\\Win64\\Shipping.exe`, sizeBytes: 85_000_000 },
        );
      }

      const aiOpts = {
        ...getAiOptions(settings),
        rootPath: folderPath.trim(),
      };
      const aiResult = await Promise.race([
        classifyProjectAssets(entries, aiOpts),
        new Promise<AssetClassificationResult>((resolve) =>
          setTimeout(
            () =>
              resolve(
                classifyProjectAssets(entries, {
                  ...aiOpts,
                  enabled: false,
                  apiKey: '',
                }) as unknown as AssetClassificationResult,
              ),
            6000,
          ),
        ),
      ]).catch(async () =>
        classifyProjectAssets(entries, {
          ...aiOpts,
          enabled: false,
          apiKey: '',
        }),
      );
      // If the timeout branch resolved with a nested promise (async offline call), await it cleanly
      const finalAiResult = await Promise.resolve(aiResult);
      setClassification(finalAiResult);

      if (!projectName.trim()) {
        const parts = folderPath.trim().replace(/[\\/]+$/, '').split(/[\\/]/);
        setProjectName(parts[parts.length - 1] || 'New Project');
      }
    } catch (err) {
      setScanError(err instanceof Error ? err.message : String(err));
    } finally {
      setScanning(false);
    }
  };

  const handleConfirmAdd = async () => {
    if (!scannedAssets || !folderPath.trim()) return;
    const totalBytes = scannedAssets.reduce((acc, a) => acc + a.size_bytes, 0);
    const isVideo =
      folderPath.toLowerCase().includes('video') ||
      folderPath.toLowerCase().includes('edit') ||
      (classification?.gameEngine.toLowerCase().includes('video') ?? false);

    const newProject: ProjectItem = {
      id: `proj-${Date.now()}`,
      name: projectName.trim() || 'Custom Project',
      root_path: folderPath.trim(),
      total_size_bytes: totalBytes > 0 || backend.isTauri() ? totalBytes : 24 * 1024 ** 3,
      tiered_size_bytes: 0,
      asset_count: scannedAssets.length,
      status: 'OnHdd',
      last_accessed: Math.floor(Date.now() / 1000),
      category: isVideo ? 'video' : 'game',
      detected_engine: classification?.gameEngine ?? 'Unknown',
    };

    await onAddProject(newProject);
    setModalOpen(false);
    setScannedAssets(null);
    setClassification(null);
    setProjectName('');
  };

  const renderStatus = (proj: ProjectItem) => {
    if (busyProjectId === proj.id || proj.status === 'Transferring') {
      return (
        <span className="inline-flex items-center gap-1.5 font-mono text-xs text-[var(--accent-amber-text)]">
          <Loader2 className="h-3.5 w-3.5 animate-spin" strokeWidth={1.5} />
          {isTh ? 'กำลังโอนย้าย...' : 'Transferring'}
        </span>
      );
    }
    if (proj.status === 'BoostedOnSsd') {
      return (
        <span className="inline-flex items-center gap-1.5 font-mono text-xs text-[var(--text-primary)]">
          <span className="h-1.5 w-1.5 rounded-full bg-amber-500" />
          {isTh ? 'อยู่บน SSD Cache' : 'Boosted on SSD'}
        </span>
      );
    }
    if (isCompressedStatus(proj.status)) {
      const algo = proj.status.Compressed.toUpperCase();
      return (
        <span className="inline-flex items-center gap-1.5 font-mono text-xs text-[var(--text-secondary)]">
          <span className="h-1.5 w-1.5 rounded-full bg-emerald-500" />
          {isTh ? `บีบอัดแล้ว (${algo})` : `Compressed (${algo})`}
        </span>
      );
    }
    return (
      <span className="inline-flex items-center gap-1.5 font-mono text-xs text-[var(--text-muted)]">
        <span className="h-1.5 w-1.5 rounded-full bg-[var(--text-muted)]" />
        {isTh ? 'อยู่บน HDD' : 'On HDD'}
      </span>
    );
  };

  return (
    <div className="space-y-6">
      {/* Header */}
      <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
        <div>
          <h1 className="text-xl font-medium text-[var(--text-primary)]">
            {t(settings.language, 'lib.title')}
          </h1>
          <p className="mt-1 text-sm text-[var(--text-secondary)]">
            {t(settings.language, 'lib.subtitle')}
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <button
            onClick={() => void handleDiscoverGames()}
            disabled={discovering}
            className="inline-flex h-9 items-center gap-2 rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-3.5 text-sm font-medium text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-hover)] disabled:opacity-50"
          >
            {discovering ? (
              <Loader2 className="h-4 w-4 animate-spin" strokeWidth={1.5} />
            ) : (
              <Radar className="h-4 w-4 text-[var(--text-secondary)]" strokeWidth={1.5} />
            )}
            {t(settings.language, 'lib.autoDetect')}
          </button>
          <button
            onClick={() => setModalOpen(true)}
            className="inline-flex h-9 items-center gap-2 rounded-lg bg-[var(--btn-primary-bg)] px-4 text-sm font-medium text-[var(--btn-primary-text)] transition-colors hover:bg-[var(--btn-primary-hover)] focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-[var(--border-input)]"
          >
            <FolderPlus className="h-4 w-4" strokeWidth={1.5} />
            {t(settings.language, 'lib.addFolder')}
          </button>
        </div>
      </div>

      {/* Pre-warm RAM Notice */}
      {prewarmNotice && (
        <div className="flex items-center justify-between gap-3 rounded-xl border border-amber-500/40 bg-[var(--bg-surface)] px-4 py-3 text-xs text-[var(--text-primary)]">
          <span>{prewarmNotice}</span>
          <button
            type="button"
            aria-label="Dismiss pre-warm notice"
            onClick={() => setPrewarmNotice(null)}
            className="rounded p-1 text-[var(--text-muted)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]"
          >
            <X className="h-3.5 w-3.5" strokeWidth={1.5} />
          </button>
        </div>
      )}

      {/* Auto-detected Steam / Epic Games */}
      {discoveredGames !== null && (
        <div className="rounded-xl border border-[var(--border-hairline)] bg-[var(--bg-surface)] p-5">
          <div className="flex items-center justify-between">
            <div>
              <h2 className="text-sm font-medium text-[var(--text-primary)]">
                {isTh
                  ? `พบเกมที่ติดตั้งไว้ (${discoveredGames.length})`
                  : `Detected installed games (${discoveredGames.length})`}
              </h2>
              <p className="mt-0.5 text-xs text-[var(--text-secondary)]">
                {isTh
                  ? 'สแกนจากคลังเกม Steam และ Epic Games ในเครื่องนี้'
                  : 'Scanned from Steam libraries and Epic Games manifests on this PC'}
              </p>
            </div>
            <button
              onClick={() => setDiscoveredGames(null)}
              aria-label="Dismiss detected games"
              className="rounded p-1 text-[var(--text-muted)] transition-colors hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]"
            >
              <X className="h-4 w-4" strokeWidth={1.5} />
            </button>
          </div>

          {discoveredGames.length === 0 ? (
            <p className="mt-3 text-xs text-[var(--text-muted)]">
              {isTh
                ? 'ไม่พบโฟลเดอร์เกม Steam หรือ Epic Games ในตำแหน่งมาตรฐาน สามารถกดปุ่ม เพิ่มโฟลเดอร์ เพื่อเลือกเองได้'
                : 'No Steam or Epic Games installations were found in standard directories. Use Add folder to browse manually'}
            </p>
          ) : (
            <div className="mt-3 grid gap-2 sm:grid-cols-2">
              {discoveredGames.map((g) => (
                <div
                  key={g.root_path}
                  className="flex items-center justify-between gap-3 rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-canvas)] p-3"
                >
                  <div className="min-w-0">
                    <div className="flex items-center gap-2">
                      <span className="truncate text-xs font-medium text-[var(--text-primary)]">{g.name}</span>
                      <span className="font-mono text-xs text-[var(--text-muted)]">{g.launcher}</span>
                    </div>
                    <p className="mt-0.5 truncate font-mono text-xs text-[var(--text-muted)]">{g.root_path}</p>
                  </div>
                  <button
                    onClick={() => void handleSelectDiscoveredGame(g)}
                    className="h-7 shrink-0 rounded-md border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-2.5 text-xs font-medium text-[var(--text-primary)] transition-colors hover:bg-[var(--bg-hover)]"
                  >
                    {isTh ? 'สแกนและเพิ่ม' : 'Scan & add'}
                  </button>
                </div>
              ))}
            </div>
          )}
        </div>
      )}

      {/* Project Cards */}
      <div className="space-y-3">
        {projects.length === 0 && (
          <div className="rounded-xl border border-dashed border-[var(--border-hairline)] bg-[var(--bg-surface)] p-8 text-center">
            <div className="text-sm font-medium text-[var(--text-primary)]">
              {isTh ? 'ยังไม่มีเกมหรือโปรเจกต์ในคลัง' : 'No projects added yet'}
            </div>
            <p className="mt-1 text-xs text-[var(--text-secondary)]">
              {isTh
                ? 'กด ค้นหาเกมอัตโนมัติ เพื่อสแกน Steam/Epic หรือกด เพิ่มโฟลเดอร์ เพื่อเลือกเอง'
                : 'Click Auto-detect games to scan Steam/Epic libraries or Add folder to browse manually'}
            </p>
          </div>
        )}
        {projects.map((proj) => {
          const isBusy = busyProjectId === proj.id;
          const isBoosted = proj.status === 'BoostedOnSsd';
          const hasSsdFiles = isBoosted || proj.tiered_size_bytes > 0;

          return (
            <div
              key={proj.id}
              className="rounded-xl border border-[var(--border-hairline)] bg-[var(--bg-surface)] p-5 transition-colors hover:border-[var(--border-input)]"
            >
              <div className="flex flex-col gap-4 lg:flex-row lg:items-center lg:justify-between">
                <div className="flex min-w-0 items-start gap-3">
                  <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-raised)] text-[var(--text-secondary)]">
                    {proj.category === 'video' ? (
                      <Film className="h-4 w-4" strokeWidth={1.5} />
                    ) : (
                      <Gamepad2 className="h-4 w-4" strokeWidth={1.5} />
                    )}
                  </div>
                  <div className="min-w-0">
                    <div className="flex flex-wrap items-center gap-3">
                      <button
                        type="button"
                        onClick={() => setDetailsProject(proj)}
                        title={
                          settings.language === 'th'
                            ? 'คลิกเพื่อดูรายการไฟล์และจัดการรายไฟล์'
                            : 'Click to inspect assets and manage per-file caching'
                        }
                        className="group inline-flex items-center gap-1 text-left text-sm font-medium text-[var(--text-primary)] transition-colors hover:underline"
                      >
                        <span>{proj.name}</span>
                        <ChevronRight
                          className="h-3.5 w-3.5 text-[var(--text-muted)] transition-transform group-hover:translate-x-0.5 group-hover:text-[var(--text-primary)]"
                          strokeWidth={1.5}
                        />
                      </button>
                      {renderStatus(proj)}
                      {proj.pinned && (
                        <span className="inline-flex items-center gap-1 rounded border border-amber-500/40 bg-amber-500/10 px-1.5 py-0.5 font-mono text-[10px] text-[var(--accent-amber-text)]">
                          <Pin className="h-2.5 w-2.5" strokeWidth={1.5} />
                          {isTh ? 'ปักหมุดแล้ว' : 'Pinned'}
                        </span>
                      )}
                      {proj.is_playing && (
                        <span className="rounded border border-emerald-500/40 bg-emerald-500/10 px-1.5 py-0.5 font-mono text-[10px] text-emerald-500">
                          {isTh ? 'กำลังเล่นอยู่' : 'Playing now'}
                        </span>
                      )}
                      {proj.detected_engine && proj.detected_engine !== 'Unknown' && (
                        <span className="font-mono text-xs text-[var(--text-muted)]">
                          {proj.detected_engine}
                        </span>
                      )}
                    </div>
                    <p className="mt-1 truncate font-mono text-xs text-[var(--text-muted)]">{proj.root_path}</p>
                    <div className="mt-2 flex flex-wrap items-center gap-4 font-mono text-xs tabular-nums text-[var(--text-muted)]">
                      <span>
                        {isTh ? 'ขนาดรวม' : 'Total'}{' '}
                        <span className="text-[var(--text-secondary)]">{formatBytes(proj.total_size_bytes)}</span>
                      </span>
                      <span>
                        {isTh ? 'ไฟล์' : 'Assets'}{' '}
                        <span className="text-[var(--text-secondary)]">{proj.asset_count}</span>
                      </span>
                      {proj.tiered_size_bytes > 0 && (
                        <span>
                          {isTh ? 'บน SSD' : 'SSD Cache'}{' '}
                          <span className="text-[var(--accent-amber-text)]">
                            {formatBytes(proj.tiered_size_bytes)}
                            {proj.boost_coverage_pct !== undefined && proj.boost_coverage_pct < 99.5
                              ? ` (${proj.boost_coverage_pct.toFixed(0)}%)`
                              : ''}
                          </span>
                        </span>
                      )}
                      {proj.compression_saved_bytes && proj.compression_saved_bytes > 0 ? (
                        <span>
                          {isTh ? 'ประหยัดได้' : 'Saved'}{' '}
                          <span className="text-emerald-500">{formatBytes(proj.compression_saved_bytes)}</span>
                        </span>
                      ) : null}
                      <span>
                        {isTh ? 'เล่นล่าสุด:' : 'Last played:'}{' '}
                        {formatRelativeTime(proj.last_played_at ?? proj.last_accessed)}
                      </span>
                    </div>
                  </div>
                </div>

                {/* Actions */}
                <div className="flex flex-wrap items-center gap-2">
                  <select
                    aria-label={`Minimum file size threshold for ${proj.name}`}
                    disabled={isBusy}
                    value={proj.min_file_size_mb ?? settings.minFileSizeMb}
                    onChange={(e) => void onUpdateProjectThreshold(proj.id, Number(e.target.value))}
                    title={
                      isTh
                        ? 'เกณฑ์ขนาดไฟล์ขั้นต่ำที่จะสแกน/จัดการสำหรับเกมนี้ (ใช้ 10–20 MB สำหรับเกม Unity/Gacha)'
                        : 'Minimum file size to scan/cache for this game (use 10-20 MB for Unity/Gacha games)'
                    }
                    className="h-8 rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-2 font-mono text-xs text-[var(--text-secondary)] focus:outline-none disabled:opacity-50"
                  >
                    <option value={100}>&ge; 100 MB</option>
                    <option value={20}>&ge; 20 MB</option>
                    <option value={10}>&ge; 10 MB</option>
                  </select>
                  <button
                    onClick={() =>
                      void onPrewarmProject(proj.id).then((res) => {
                        if (res) {
                          setPrewarmNotice(
                            isTh
                              ? `อุ่นไฟล์ ${proj.name} เข้า Standby RAM แล้ว ${formatBytes(res.bytes_warmed)} (${res.files_warmed} ไฟล์) · RAM ว่างขณะนั้น ${formatBytes(res.available_ram_before_bytes)}`
                              : `Pre-warmed ${proj.name}: ${formatBytes(res.bytes_warmed)} (${res.files_warmed} files) into Standby RAM · ${formatBytes(res.available_ram_before_bytes)} RAM was free`,
                          );
                        }
                      })
                    }
                    disabled={isBusy || proj.asset_count === 0}
                    title={
                      proj.asset_count === 0
                        ? isTh
                          ? 'ไม่พบไฟล์ Asset ในโฟลเดอร์นี้ (อาจย้ายหรือถอนการติดตั้งแล้ว)'
                          : 'No asset files found in this folder (may have been moved or uninstalled)'
                        : isTh
                          ? 'อ่านไฟล์ Asset ใหญ่เข้า Windows Standby RAM ล่วงหน้าก่อนเปิดเกม (ไม่เขียนลง SSD)'
                          : 'Read game assets into Windows Standby RAM before launch (zero SSD writes)'
                    }
                    className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-2.5 text-xs font-medium text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] disabled:opacity-50"
                  >
                    <Flame className="h-3.5 w-3.5 text-[var(--accent-amber-text)]" strokeWidth={1.5} />
                    {t(settings.language, 'lib.prewarm')}
                  </button>
                  <button
                    onClick={() => void onTogglePinProject(proj.id)}
                    disabled={isBusy}
                    title={
                      isTh
                        ? proj.pinned
                          ? 'เลิกปักหมุด (อนุญาตให้ LRU ล้างออกเมื่อไม่ได้เล่น)'
                          : 'ปักหมุดเกมนี้ (ป้องกันไม่ให้ LRU ล้างออกจาก SSD)'
                        : proj.pinned
                          ? 'Unpin game (allow LRU eviction)'
                          : 'Pin game (protect from LRU eviction)'
                    }
                    className={`inline-flex h-8 items-center gap-1.5 rounded-lg border px-2.5 text-xs font-medium transition-colors disabled:opacity-50 ${
                      proj.pinned
                        ? 'border-amber-500/40 bg-amber-500/10 text-[var(--accent-amber-text)]'
                        : 'border-[var(--border-hairline)] bg-[var(--bg-raised)] text-[var(--text-secondary)] hover:bg-[var(--bg-hover)]'
                    }`}
                  >
                    <Pin className="h-3.5 w-3.5" strokeWidth={1.5} />
                    {proj.pinned ? t(settings.language, 'lib.pinned') : t(settings.language, 'lib.pin')}
                  </button>
                  {onToggleAutoBoostProject && (
                    <button
                      type="button"
                      onClick={() => void onToggleAutoBoostProject(proj.id)}
                      disabled={isBusy}
                      title={
                        proj.auto_boost_on_exit
                          ? isTh
                            ? 'เปิดการคัดลอกขึ้น SSD อัตโนมัติหลังออกจากเกมนี้ (คลิกเพื่อปิด)'
                            : 'Auto-copy on exit enabled for this game (click to disable)'
                          : isTh
                            ? 'ปิดการคัดลอกขึ้น SSD อัตโนมัติสำหรับเกมนี้ (คลิกเพื่อเปิด)'
                            : 'Auto-copy on exit disabled for this game (click to enable)'
                      }
                      className={`inline-flex h-8 items-center gap-1.5 rounded-lg border px-2.5 text-xs font-medium transition-colors disabled:opacity-50 ${
                        proj.auto_boost_on_exit
                          ? 'border-emerald-500/40 bg-emerald-500/10 text-emerald-500'
                          : 'border-[var(--border-hairline)] bg-[var(--bg-raised)] text-[var(--text-muted)] hover:bg-[var(--bg-hover)]'
                      }`}
                    >
                      {isTh
                        ? proj.auto_boost_on_exit
                          ? 'ย้ายอัตโนมัติ: เปิด'
                          : 'ย้ายอัตโนมัติ: ปิด'
                        : proj.auto_boost_on_exit
                          ? 'Auto-copy: ON'
                          : 'Auto-copy: OFF'}
                    </button>
                  )}
                  {hasSsdFiles && (
                    <button
                      onClick={() => onRestoreProject(proj.id)}
                      disabled={isBusy}
                      title={
                        isTh
                          ? 'คืนไฟล์จาก SSD Cache กลับไปไว้บน HDD ตามเดิมและลบ Symlink'
                          : 'Restore cached files from SSD back to HDD and remove symlinks'
                      }
                      className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-3 text-xs font-medium text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-hover)] disabled:opacity-50 focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-[var(--border-input)]"
                    >
                      <RotateCcw className="h-3.5 w-3.5 text-[var(--text-secondary)]" strokeWidth={1.5} />
                      {t(settings.language, 'lib.restoreHdd')}
                    </button>
                  )}

                  {(!isBoosted || proj.tiered_size_bytes < proj.total_size_bytes) && (
                    <button
                      onClick={() => onBoostProject(proj.id)}
                      disabled={isBusy || proj.asset_count === 0}
                      title={
                        proj.asset_count === 0
                          ? isTh
                            ? 'ไม่พบไฟล์ Asset ในโฟลเดอร์นี้ (อาจย้ายหรือถอนการติดตั้งแล้ว)'
                            : 'No asset files found in this folder (may have been moved or uninstalled)'
                          : isTh
                            ? 'คัดลอกไฟล์ Asset ใหญ่ขึ้น SSD Cache แล้วสร้าง NTFS Symlink (เร่งความเร็วโหลด)'
                            : 'Copy heavy assets to SSD Cache via NTFS Symlinks for faster loading'
                      }
                      className="inline-flex h-8 items-center gap-1.5 rounded-lg bg-[var(--btn-primary-bg)] px-3 text-xs font-medium text-[var(--btn-primary-text)] transition-colors hover:bg-[var(--btn-primary-hover)] disabled:opacity-50 focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-[var(--border-input)]"
                    >
                      <Zap className="h-3.5 w-3.5" strokeWidth={1.5} />
                      {t(settings.language, 'lib.copySsd')}
                    </button>
                  )}

                  {!hasSsdFiles && !isCompressedStatus(proj.status) && (
                    <button
                      onClick={() => onCompressProject(proj.id, 'Xpress8k')}
                      disabled={isBusy || proj.asset_count === 0}
                      title={
                        proj.asset_count === 0
                          ? isTh
                            ? 'ไม่พบไฟล์ Asset ในโฟลเดอร์นี้ (อาจย้ายหรือถอนการติดตั้งแล้ว)'
                            : 'No asset files found in this folder (may have been moved or uninstalled)'
                          : isTh
                            ? 'บีบอัดไฟล์เกมบน HDD ด้วย Windows XPRESS8K เพื่อประหยัดพื้นที่ (ไม่ใช้พื้นที่ SSD)'
                            : 'Compress game assets on HDD with Windows XPRESS8K to save space (0 SSD usage)'
                      }
                      className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-3 text-xs font-medium text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-hover)] disabled:opacity-50 focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-[var(--border-input)]"
                    >
                      <Archive className="h-3.5 w-3.5 text-[var(--text-secondary)]" strokeWidth={1.5} />
                      {t(settings.language, 'lib.compress')}
                    </button>
                  )}

                  {isBusy && onCancelOperation && (!transferProgress || transferProgress.project_root !== proj.root_path) && (
                    <button
                      type="button"
                      onClick={() => void onCancelOperation(proj.id)}
                      disabled={cancellingProjectId === proj.id}
                      className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-rose-500/40 bg-rose-500/10 px-3 text-xs font-medium text-rose-500 transition-colors hover:bg-rose-500/20 disabled:opacity-50"
                    >
                      <X className="h-3.5 w-3.5" strokeWidth={1.5} />
                      {cancellingProjectId === proj.id
                        ? settings.language === 'th'
                          ? 'กำลังยกเลิก...'
                          : 'Cancelling...'
                        : settings.language === 'th'
                          ? 'ยกเลิก'
                          : 'Cancel'}
                    </button>
                  )}

                  <button
                    onClick={() => onRemoveProject(proj.id)}
                    disabled={isBusy}
                    title={
                      isTh
                        ? 'นำออกจากรายการ (ไม่ลบไฟล์เกมจริง)'
                        : 'Remove from library (does not delete game files)'
                    }
                    aria-label={`Remove ${proj.name} from library`}
                    className="flex h-8 w-8 items-center justify-center rounded-lg text-[var(--text-muted)] transition-colors hover:bg-[var(--bg-hover)] hover:text-rose-500 disabled:opacity-50 focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-[var(--border-input)]"
                  >
                    <Trash2 className="h-4 w-4" strokeWidth={1.5} />
                  </button>
                </div>
              </div>

              {isBusy && transferProgress && transferProgress.project_root === proj.root_path && (
                <div className="mt-4 border-t border-[var(--border-subtle)] pt-3">
                  <div className="flex flex-wrap items-center justify-between gap-2 font-mono text-xs tabular-nums">
                    <span className="truncate text-[var(--text-secondary)]">
                      {transferProgress.current_file} ({transferProgress.file_index}/{transferProgress.total_files})
                    </span>
                    <div className="flex items-center gap-2.5">
                      <span className="text-[var(--accent-amber-text)]">
                        {transferProgress.percent.toFixed(0)}% · {transferProgress.speed_mb_s.toFixed(1)} MB/s
                      </span>
                      {onCancelOperation && (
                        <button
                          type="button"
                          onClick={() => void onCancelOperation(proj.id)}
                          disabled={cancellingProjectId === proj.id}
                          className="inline-flex h-6 items-center gap-1 rounded border border-rose-500/40 bg-rose-500/10 px-2 font-sans text-[11px] font-medium text-rose-500 transition-colors hover:bg-rose-500/20 disabled:opacity-50"
                        >
                          <X className="h-3 w-3" strokeWidth={1.5} />
                          {cancellingProjectId === proj.id
                            ? settings.language === 'th'
                              ? 'กำลังยกเลิก...'
                              : 'Cancelling...'
                            : settings.language === 'th'
                              ? 'ยกเลิก'
                              : 'Cancel'}
                        </button>
                      )}
                    </div>
                  </div>
                  <div className="mt-2 h-1.5 w-full overflow-hidden rounded-sm bg-[var(--bg-track)]">
                    <div
                      className="h-full bg-amber-500"
                      style={{ width: `${transferProgress.percent}%` }}
                    />
                  </div>
                </div>
              )}
            </div>
          );
        })}
      </div>

      {/* Add Folder & Classifier Modal */}
      {modalOpen && (
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-[var(--bg-backdrop)] p-4">
          <div className="w-full max-w-2xl rounded-2xl border border-[var(--border-input)] bg-[var(--bg-surface)] p-6">
            <div className="flex items-center justify-between">
              <h2 className="text-base font-medium text-[var(--text-primary)]">
                Add game or video folder
              </h2>
              <button
                onClick={() => setModalOpen(false)}
                aria-label="Close modal"
                className="flex h-8 w-8 items-center justify-center rounded-lg text-[var(--text-muted)] transition-colors hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]"
              >
                <X className="h-4 w-4" strokeWidth={1.5} />
              </button>
            </div>

            <div className="mt-4 space-y-4">
              <div>
                <label className="block text-xs font-medium text-[var(--text-secondary)]">
                  Folder path (HDD)
                </label>
                <div className="mt-1.5 flex gap-2">
                  <input
                    type="text"
                    value={folderPath}
                    onChange={(e) => setFolderPath(e.target.value)}
                    placeholder="D:\SteamLibrary\steamapps\common\Palworld"
                    className="h-9 flex-1 rounded-lg border border-[var(--border-input)] bg-[var(--bg-canvas)] px-3 font-mono text-sm text-[var(--text-primary)] focus:border-[var(--accent-amber)] focus:outline-none"
                  />
                  {backend.isTauri() && (
                    <button
                      type="button"
                      onClick={() => void handleBrowseFolder()}
                      className="inline-flex h-9 items-center gap-1.5 rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-3 text-xs font-medium text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-hover)]"
                    >
                      <FolderOpen className="h-4 w-4 text-[var(--text-secondary)]" strokeWidth={1.5} />
                      Browse
                    </button>
                  )}
                  <button
                    onClick={handleScanAndClassify}
                    disabled={scanning}
                    className="inline-flex h-9 items-center gap-2 rounded-lg bg-[var(--btn-primary-bg)] px-4 text-xs font-medium text-[var(--btn-primary-text)] transition-colors hover:bg-[var(--btn-primary-hover)] disabled:opacity-50"
                  >
                    {scanning ? (
                      <Loader2 className="h-4 w-4 animate-spin" strokeWidth={1.5} />
                    ) : (
                      <ScanSearch className="h-4 w-4" strokeWidth={1.5} />
                    )}
                    Scan &amp; classify
                  </button>
                </div>
                {!backend.isTauri() && (
                  <div className="mt-2 flex flex-wrap gap-2 text-xs">
                    <button
                      type="button"
                      onClick={() => setFolderPath('D:\\SteamLibrary\\steamapps\\common\\Palworld')}
                      className="rounded-md border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-2.5 py-1 text-[var(--text-secondary)] transition-colors hover:text-[var(--text-primary)]"
                    >
                      Preset: UE5 game
                    </button>
                    <button
                      type="button"
                      onClick={() => setFolderPath('E:\\VideoProjects\\Client_4K_Edit')}
                      className="rounded-md border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-2.5 py-1 text-[var(--text-secondary)] transition-colors hover:text-[var(--text-primary)]"
                    >
                      Preset: 4K video project
                    </button>
                  </div>
                )}
                {scanError && (
                  <p className="mt-2 font-mono text-xs text-rose-500">{scanError}</p>
                )}
              </div>

              <div>
                <label className="block text-xs font-medium text-[var(--text-secondary)]">Project name</label>
                <input
                  type="text"
                  value={projectName}
                  onChange={(e) => setProjectName(e.target.value)}
                  placeholder="Detected from folder name"
                  className="mt-1.5 h-9 w-full rounded-lg border border-[var(--border-input)] bg-[var(--bg-canvas)] px-3 text-sm text-[var(--text-primary)] focus:border-[var(--accent-amber)] focus:outline-none"
                />
              </div>

              {classification && (
                <div className="rounded-xl border border-[var(--border-hairline)] bg-[var(--bg-canvas)] p-4 text-sm">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="font-medium text-[var(--text-primary)]">
                      Engine: {classification.gameEngine}
                    </div>
                    <span className="font-mono text-xs text-[var(--text-muted)]">
                      source: {classification.source}
                    </span>
                  </div>

                  <p className="mt-1.5 text-xs text-[var(--text-secondary)]">{classification.reasoning}</p>

                  <div className="mt-3 grid gap-3 sm:grid-cols-2">
                    <div>
                      <div className="flex items-center gap-1.5 text-xs font-medium text-rose-500">
                        <ShieldAlert className="h-3.5 w-3.5" strokeWidth={1.5} />
                        Excluded protected dirs
                      </div>
                      <div className="mt-1.5 flex flex-wrap gap-1.5">
                        {classification.excludeDirs.map((dir) => (
                          <span
                            key={dir}
                            className="rounded border border-[var(--border-hairline)] bg-[var(--bg-surface)] px-2 py-0.5 font-mono text-xs text-[var(--text-secondary)]"
                          >
                            {dir}
                          </span>
                        ))}
                      </div>
                    </div>

                    <div>
                      <div className="text-xs font-medium text-emerald-500">
                        Compression: {classification.recommendedCompression}
                      </div>
                      <div className="mt-1.5 flex flex-wrap gap-1.5">
                        {classification.boostExtensions.slice(0, 8).map((ext) => (
                          <span
                            key={ext}
                            className="rounded border border-[var(--border-hairline)] bg-[var(--bg-surface)] px-2 py-0.5 font-mono text-xs text-[var(--text-secondary)]"
                          >
                            {ext}
                          </span>
                        ))}
                      </div>
                    </div>
                  </div>
                </div>
              )}

              {scannedAssets && (
                <div className="max-h-40 overflow-y-auto rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-canvas)] p-3">
                  <div className="mb-2 font-mono text-xs tabular-nums text-[var(--text-muted)]">
                    {scannedAssets.length} eligible asset(s) (&ge; {settings.minFileSizeMb} MB)
                  </div>
                  <div className="space-y-1.5">
                    {scannedAssets.map((a) => (
                      <div key={a.path} className="flex items-center justify-between text-xs">
                        <span className="truncate font-mono text-[var(--text-secondary)]">{a.relative_path}</span>
                        <span className="ml-3 shrink-0 font-mono tabular-nums text-[var(--accent-amber-text)]">
                          {formatBytes(a.size_bytes)}
                        </span>
                      </div>
                    ))}
                  </div>
                </div>
              )}
            </div>

            <div className="mt-6 flex justify-end gap-2">
              <button
                onClick={() => setModalOpen(false)}
                className="h-9 rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-4 text-xs font-medium text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-hover)]"
              >
                Cancel
              </button>
              <button
                onClick={handleConfirmAdd}
                disabled={!scannedAssets}
                className="h-9 rounded-lg bg-[var(--btn-primary-bg)] px-4 text-xs font-medium text-[var(--btn-primary-text)] transition-colors hover:bg-[var(--btn-primary-hover)] disabled:opacity-40"
              >
                Add to library
              </button>
            </div>
          </div>
        </div>
      )}

      {detailsProject && (
        <ProjectDetailsModal
          project={detailsProject}
          settings={settings}
          onClose={() => setDetailsProject(null)}
          onBoostAllProject={onBoostProject}
          onRestoreAllProject={onRestoreProject}
          onSyncDiskState={(ssdBytes, totalBytes, assetCount) => {
            onSyncProjectDiskState?.(detailsProject.id, ssdBytes, totalBytes, assetCount);
          }}
          onFileChanged={() => {
            void onRefresh?.();
          }}
          onAppendActivity={onAppendActivity}
        />
      )}
    </div>
  );
}
