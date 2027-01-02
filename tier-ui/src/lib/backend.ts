import { invoke } from '@tauri-apps/api/core';
import type { TierAiOptions } from '@tierbolt/tier-ai';
import type { FontSize, Language } from './i18n';

export type CompressionAlgo = 'Xpress4k' | 'Xpress8k' | 'Xpress16k' | 'Lzx' | 'None';

export type TierStatus =
  | 'OnHdd'
  | { Compressed: CompressionAlgo }
  | 'BoostedOnSsd'
  | 'Transferring';

export interface DashboardStats {
  hdd_total_bytes: number;
  hdd_free_bytes: number;
  ssd_quota_bytes: number;
  ssd_used_bytes: number;
  tbw_bytes: number;
  active_boosted_projects: number;
  symlink_privilege_ok: boolean;
}

export interface ScannedAsset {
  path: string;
  relative_path: string;
  size_bytes: number;
  extension: string;
  status: TierStatus;
}

export interface AssetFolderInfo {
  relative_dir: string;
  file_count: number;
  total_bytes: number;
  is_junction: boolean;
}

export interface ProjectItem {
  id: string;
  name: string;
  root_path: string;
  total_size_bytes: number;
  tiered_size_bytes: number;
  asset_count: number;
  status: TierStatus;
  last_accessed: number;
  last_played_at?: number;
  pinned?: boolean;
  auto_boost_on_exit?: boolean;
  boost_coverage_pct?: number;
  cache_status?: 'healthy' | 'patched' | 'broken' | 'modified';
  is_playing?: boolean;
  min_file_size_mb?: number;
  exe_name?: string | null;
  category?: 'game' | 'video';
  detected_engine?: string;
  compression_saved_bytes?: number;
}

export interface BoostProjectResult {
  boosted_count: number;
  copied_bytes: number;
  total_candidate_bytes: number;
  coverage_pct: number;
  skipped_due_to_quota_bytes: number;
  needs_more_quota: boolean;
  recommended_quota_gb: number;
  stopped_by_free_space_guardrail: boolean;
}

export interface CacheValidationItem {
  tx_id: string;
  source_path: string;
  target_path: string;
  status: 'healthy' | 'patched_on_source' | 'broken_symlink' | 'target_modified';
  cleaned_stale_bytes: number;
}

export interface CacheValidationReport {
  checked_count: number;
  healthy_count: number;
  patched_count: number;
  broken_count: number;
  modified_count: number;
  cleaned_bytes: number;
  items: CacheValidationItem[];
}

export interface GameActivityEvent {
  project_id: string;
  status: 'playing' | 'exited';
  last_played_at: number;
}

export interface GameAutoAddedEvent {
  id: string;
  name: string;
  root_path: string;
  total_size_bytes: number;
  asset_count: number;
  last_played_at: number;
}

const IGNORED_ROOTS_KEY = 'tierbolt.ui.ignoredRoots.v1';

export function loadIgnoredRoots(): string[] {
  try {
    const raw = localStorage.getItem(IGNORED_ROOTS_KEY);
    if (raw) {
      const parsed = JSON.parse(raw);
      if (Array.isArray(parsed)) return parsed as string[];
    }
  } catch {
    // ignore
  }
  return [];
}

export function addIgnoredRoot(rootPath: string): void {
  const norm = rootPath.trim();
  if (!norm) return;
  const existing = loadIgnoredRoots();
  if (existing.some((p) => p.toLowerCase() === norm.toLowerCase())) return;
  const updated = [...existing, norm];
  try {
    localStorage.setItem(IGNORED_ROOTS_KEY, JSON.stringify(updated));
  } catch {
    // ignore
  }
  persistUiStateToDisk('ignored.json', updated);
}

export function removeIgnoredRoot(rootPath: string): void {
  const norm = rootPath.trim().toLowerCase();
  const filtered = loadIgnoredRoots().filter((p) => p.toLowerCase() !== norm);
  try {
    localStorage.setItem(IGNORED_ROOTS_KEY, JSON.stringify(filtered));
  } catch {
    // ignore
  }
  persistUiStateToDisk('ignored.json', filtered);
}

export interface PostGameNotification {
  project_id: string;
  project_name: string;
  copied_bytes: number;
  total_candidate_bytes: number;
  coverage_pct: number;
  needs_more_quota: boolean;
  recommended_quota_gb: number;
  stopped_by_free_space: boolean;
}

export interface PrewarmResult {
  files_warmed: number;
  bytes_warmed: number;
  shader_files_warmed?: number;
  shader_bytes_warmed?: number;
  available_ram_before_bytes: number;
  ram_budget_bytes: number;
  skipped_due_to_ram_limit: boolean;
}

export interface LiveSystemMonitor {
  total_ram_bytes: number;
  used_ram_bytes: number;
  available_ram_bytes: number;
  standby_cache_bytes: number;
  disk_read_bytes_per_sec: number;
  disk_write_bytes_per_sec: number;
}

export interface ClearStandbyResult {
  standby_before_bytes: number;
  standby_after_bytes: number;
  freed_bytes: number;
}

export interface ShaderCacheEntry {
  name: string;
  path: string;
  exists: boolean;
  size_bytes: number;
  drive_letter: string;
  on_ssd: boolean;
}

export type ActivityActionType =
  | 'copy_ssd'
  | 'restore_hdd'
  | 'compress'
  | 'integrity_check'
  | 'benchmark';

export interface ActivityLogItem {
  id: string;
  timestamp: number;
  action: ActivityActionType;
  title: string;
  detail: string;
}

const ACTIVITY_LOG_KEY = 'tierbolt.ui.activityLog.v1';

export function loadActivityLog(): ActivityLogItem[] {
  try {
    const raw = localStorage.getItem(ACTIVITY_LOG_KEY);
    if (raw) {
      const parsed = JSON.parse(raw);
      if (Array.isArray(parsed)) return parsed as ActivityLogItem[];
    }
  } catch {
    // ignore corrupt log
  }
  return [];
}

export function appendActivityLog(
  entry: Omit<ActivityLogItem, 'id' | 'timestamp'>,
): ActivityLogItem[] {
  const nextItem: ActivityLogItem = {
    ...entry,
    id: `act-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
    timestamp: Math.floor(Date.now() / 1000),
  };
  const updated = [nextItem, ...loadActivityLog()].slice(0, 20);
  try {
    localStorage.setItem(ACTIVITY_LOG_KEY, JSON.stringify(updated));
  } catch {
    // ignore
  }
  persistUiStateToDisk('activity.json', updated);
  return updated;
}

export function clearActivityLog(): ActivityLogItem[] {
  try {
    localStorage.removeItem(ACTIVITY_LOG_KEY);
  } catch {
    // ignore
  }
  persistUiStateToDisk('activity.json', []);
  return [];
}

export interface RamDiskConfig {
  mount_point: string;
  size_mb: number;
  target_shader_dir: string;
  backup_dir: string;
}

export interface RamDiskStatus {
  mounted: boolean;
  mount_point: string | null;
  size_mb: number;
  used_mb: number;
  system_ram_mb: number;
  max_allowed_mb: number;
  eligible: boolean;
  last_synced_at: number | null;
}

export interface RecoveryStatus {
  status: 'clean' | 'recovered' | 'warning';
  incomplete_found: number;
  rolled_back: number;
  completed: number;
  last_checked_at: number;
  sample_error_log?: string;
}

export interface RuntimeInfo {
  mode: 'portable' | 'installed';
  service_connected: boolean;
  journal_path: string;
  symlink_privilege_ok: boolean;
}

export interface DiscoveredGame {
  name: string;
  root_path: string;
  launcher: string;
}

export type ThemeMode = 'system' | 'dark' | 'light';

export interface StorageDriveInfo {
  name: string;
  mount_point: string;
  kind: 'SSD' | 'HDD' | 'Unknown' | string;
  bus_type: string;
  hardware_label: string;
  model: string;
  speed_tier: number;
  file_system: string;
  total_bytes: number;
  available_bytes: number;
}

export interface DriveBenchmarkResult {
  path: string;
  size_mb: number;
  write_mb_s: number;
  read_mb_s: number;
}

export interface TransferProgress {
  project_root: string;
  current_file: string;
  file_index: number;
  total_files: number;
  bytes_done: number;
  total_bytes: number;
  percent: number;
  speed_mb_s: number;
}

export interface AppSettings {
  ssdCachePath: string;
  maxQuotaGb: number;
  minFileSizeMb: number;
  autoWatcherEnabled: boolean;
  autoBoostOnExit: boolean;
  lruCooldownHours: number;
  whitelistExtensions: string[];
  blacklistExtensions: string[];
  blacklistDirs: string[];
  aiEnabled: boolean;
  geminiApiKey: string;
  theme: ThemeMode;
  language: Language;
  fontSize: FontSize;
}

export const DEFAULT_SETTINGS: AppSettings = {
  ssdCachePath: 'C:\\SmartTierCache',
  maxQuotaGb: 50,
  minFileSizeMb: 100,
  autoWatcherEnabled: true,
  autoBoostOnExit: false,
  lruCooldownHours: 72,
  whitelistExtensions: [
    '.pak', '.vpk', '.archive', '.ucas', '.utoc', '.cas',
    '.ba2', '.bsa', '.big', '.pck', '.obb', '.bundle',
    '.assets', '.unity3d', '.resource', '.grp',
    '.chk', '.bin', '.blk', '.bank', '.cpk', '.awb', '.usm', '.dat',
    '.mp4', '.mov', '.mkv', '.mxf', '.braw', '.r3d', '.wav', '.avi',
  ],
  blacklistExtensions: [
    '.exe', '.dll', '.sys', '.bat', '.cmd', '.ps1',
    '.ini', '.cfg', '.json', '.xml', '.manifest',
  ],
  blacklistDirs: [
    'EasyAntiCheat', 'BattlEye', 'Vanguard', 'GameGuard',
    'Binaries', 'Engine', 'Redist', '_CommonRedist', '.git',
  ],
  aiEnabled: false,
  geminiApiKey: '',
  theme: 'system',
  language: 'th',
  fontSize: 'md',
};

export function applyFontSize(size: FontSize | undefined): void {
  if (typeof document === 'undefined') return;
  const px = size === 'sm' ? '14px' : size === 'lg' ? '18px' : '16px';
  document.documentElement.style.fontSize = px;
}

export function applyTheme(mode: ThemeMode): 'dark' | 'light' {
  const prefersDark =
    typeof window !== 'undefined' &&
    window.matchMedia &&
    window.matchMedia('(prefers-color-scheme: dark)').matches;
  const resolved: 'dark' | 'light' =
    mode === 'system' ? (prefersDark ? 'dark' : 'light') : mode;
  if (typeof document !== 'undefined') {
    document.documentElement.setAttribute('data-theme', resolved);
  }
  return resolved;
}

const SETTINGS_STORAGE_KEY = 'tierbolt.settings.v1';
const PROJECTS_STORAGE_KEY = 'tierbolt.projects.v1';
const TAURI_PROJECTS_STORAGE_KEY = 'tierbolt.tauri.projects.v1';

export function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

function persistUiStateToDisk(filename: string, data: unknown): void {
  if (!isTauriRuntime()) return;
  void invoke('save_ui_state', {
    filename,
    content: JSON.stringify(data, null, 2),
  }).catch(() => {
    // ignore background persistence failure
  });
}

function mergeWhitelistExtensions(saved?: string[]): string[] {
  const seen = new Set<string>();
  const merged: string[] = [];
  for (const ext of [...(saved ?? []), ...DEFAULT_SETTINGS.whitelistExtensions]) {
    const trimmed = ext.trim();
    if (!trimmed) continue;
    const normalized = trimmed.startsWith('.') ? trimmed.toLowerCase() : `.${trimmed.toLowerCase()}`;
    if (!seen.has(normalized)) {
      seen.add(normalized);
      merged.push(normalized);
    }
  }
  return merged;
}

export function loadSettings(): AppSettings {
  try {
    const raw = localStorage.getItem(SETTINGS_STORAGE_KEY);
    if (!raw) return { ...DEFAULT_SETTINGS };
    const parsed = JSON.parse(raw) as Partial<AppSettings>;
    return {
      ...DEFAULT_SETTINGS,
      ...parsed,
      whitelistExtensions: mergeWhitelistExtensions(parsed.whitelistExtensions),
    };
  } catch {
    return { ...DEFAULT_SETTINGS };
  }
}

export function saveSettings(settings: AppSettings): void {
  if (isTauriRuntime()) {
    // Store GEMINI_API_KEY encrypted via Windows DPAPI, never plaintext in settings.json / localStorage
    const stripped: AppSettings = { ...settings, geminiApiKey: '' };
    localStorage.setItem(SETTINGS_STORAGE_KEY, JSON.stringify(stripped));
    persistUiStateToDisk('settings.json', stripped);
    void invoke('save_secure_api_key', { key: settings.geminiApiKey ?? '' }).catch(() => {
      // ignore
    });
    return;
  }
  localStorage.setItem(SETTINGS_STORAGE_KEY, JSON.stringify(settings));
}

export function getAiOptions(settings?: AppSettings): TierAiOptions {
  const s = settings ?? loadSettings();
  return {
    enabled: s.aiEnabled,
    // Pass empty string instead of undefined so browser code never falls back to process.env
    apiKey: s.geminiApiKey ?? '',
  };
}

export function formatBytes(bytes: number, decimals = 1): string {
  if (bytes <= 0) return '0 B';
  const k = 1024;
  const sizes = ['B', 'KB', 'MB', 'GB', 'TB'];
  const i = Math.floor(Math.log(bytes) / Math.log(k));
  const value = bytes / Math.pow(k, i);
  return `${value.toFixed(i >= 2 ? decimals : 0)} ${sizes[i]}`;
}

export function formatRelativeTime(epochSec: number | null | undefined): string {
  if (!epochSec) return 'Never';
  const diff = Math.max(0, Math.floor(Date.now() / 1000) - epochSec);
  if (diff < 60) return 'Just now';
  if (diff < 3600) return `${Math.floor(diff / 60)}m ago`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}h ago`;
  return `${Math.floor(diff / 86400)}d ago`;
}

export function isCompressedStatus(status: TierStatus): status is { Compressed: CompressionAlgo } {
  return typeof status === 'object' && status !== null && 'Compressed' in status;
}

// --- Stateful Dev Mock Store (for browser dev without Tauri) ---

const GB = 1024 ** 3;
const TB = 1024 ** 4;

const INITIAL_MOCK_PROJECTS: ProjectItem[] = [
  {
    id: 'cp2077',
    name: 'Cyberpunk 2077',
    root_path: 'D:\\SteamLibrary\\steamapps\\common\\Cyberpunk 2077',
    total_size_bytes: 72.4 * GB,
    tiered_size_bytes: 12.4 * GB,
    asset_count: 14,
    status: 'BoostedOnSsd',
    last_accessed: Math.floor(Date.now() / 1000) - 1800,
    exe_name: 'Cyberpunk2077.exe',
    category: 'game',
    detected_engine: 'REDengine 4',
  },
  {
    id: 'wukong',
    name: 'Black Myth: Wukong',
    root_path: 'D:\\Games\\BlackMythWukong',
    total_size_bytes: 118.2 * GB,
    tiered_size_bytes: 0,
    asset_count: 22,
    status: { Compressed: 'Xpress8k' },
    last_accessed: Math.floor(Date.now() / 1000) - 86400 * 3,
    exe_name: 'b1-Win64-Shipping.exe',
    category: 'game',
    detected_engine: 'Unreal Engine 5',
    compression_saved_bytes: 28.6 * GB,
  },
  {
    id: 'doc-4k',
    name: '4K Documentary Edit',
    root_path: 'E:\\Projects\\4K_Doc_Edit',
    total_size_bytes: 64.0 * GB,
    tiered_size_bytes: 6.0 * GB,
    asset_count: 9,
    status: 'BoostedOnSsd',
    last_accessed: Math.floor(Date.now() / 1000) - 5400,
    exe_name: 'Resolve.exe',
    category: 'video',
    detected_engine: 'DaVinci Resolve Media',
  },
  {
    id: 'cs2',
    name: 'Counter-Strike 2',
    root_path: 'D:\\SteamLibrary\\steamapps\\common\\Counter-Strike Global Offensive',
    total_size_bytes: 34.8 * GB,
    tiered_size_bytes: 0,
    asset_count: 11,
    status: 'OnHdd',
    last_accessed: Math.floor(Date.now() / 1000) - 86400 * 7,
    exe_name: 'cs2.exe',
    category: 'game',
    detected_engine: 'Source 2',
  },
];

let mockSymlinkOk = true;
let mockTbwBytes = 42.6 * GB;
let mockRamDisk: RamDiskStatus = {
  mounted: false,
  mount_point: null,
  size_mb: 0,
  used_mb: 0,
  system_ram_mb: 32768,
  max_allowed_mb: 4915, // 15% of 32 GB
  eligible: true,
  last_synced_at: Math.floor(Date.now() / 1000) - 7200,
};

function loadMockProjects(): ProjectItem[] {
  const key = isTauriRuntime() ? TAURI_PROJECTS_STORAGE_KEY : PROJECTS_STORAGE_KEY;
  try {
    const raw = localStorage.getItem(key);
    if (!raw) return isTauriRuntime() ? [] : [...INITIAL_MOCK_PROJECTS];
    const parsed = JSON.parse(raw) as ProjectItem[];
    return parsed.map((p) => ({ ...p, is_playing: false }));
  } catch {
    return isTauriRuntime() ? [] : [...INITIAL_MOCK_PROJECTS];
  }
}

function saveMockProjects(projects: ProjectItem[]): void {
  const key = isTauriRuntime() ? TAURI_PROJECTS_STORAGE_KEY : PROJECTS_STORAGE_KEY;
  // Never persist live runtime playing status to disk or localStorage.
  const sanitized = projects.map((p) => ({ ...p, is_playing: false }));
  localStorage.setItem(key, JSON.stringify(sanitized));
  persistUiStateToDisk('projects.json', sanitized);
}

// --- Unified Backend API ---

function buildScanConfig(settings: AppSettings, minSizeMbOverride?: number) {
  return {
    min_size_bytes: (minSizeMbOverride ?? settings.minFileSizeMb) * 1024 * 1024,
    whitelist_extensions: settings.whitelistExtensions,
    blacklist_extensions: settings.blacklistExtensions,
    blacklist_dirs: settings.blacklistDirs,
  };
}

export const backend = {
  isTauri: isTauriRuntime,

  async hydrateFromDisk(): Promise<{
    projects: ProjectItem[];
    settings: AppSettings;
    activityLog: ActivityLogItem[];
  }> {
    if (!isTauriRuntime()) {
      return {
        projects: loadMockProjects(),
        settings: loadSettings(),
        activityLog: loadActivityLog(),
      };
    }

    const loadOrMigrate = async <T>(
      filename: string,
      fallback: () => T,
    ): Promise<T> => {
      try {
        const raw = await invoke<string | null>('load_ui_state', { filename });
        if (raw) {
          return JSON.parse(raw) as T;
        }
      } catch {
        // ignore read/parse error
      }
      const local = fallback();
      persistUiStateToDisk(filename, local);
      return local;
    };

    const [diskProjects, diskSettings, diskActivity, diskIgnored, dpapiKey] = await Promise.all([
      loadOrMigrate<ProjectItem[]>('projects.json', loadMockProjects),
      loadOrMigrate<AppSettings>('settings.json', loadSettings),
      loadOrMigrate<ActivityLogItem[]>('activity.json', loadActivityLog),
      loadOrMigrate<string[]>('ignored.json', loadIgnoredRoots),
      invoke<string>('load_secure_api_key').catch(() => ''),
    ]);

    const resolvedKey = dpapiKey || diskSettings.geminiApiKey || '';
    if (!dpapiKey && diskSettings.geminiApiKey) {
      // Migrate legacy plaintext key from settings.json into DPAPI and clear plaintext
      void invoke('save_secure_api_key', { key: diskSettings.geminiApiKey }).catch(() => {});
      persistUiStateToDisk('settings.json', { ...diskSettings, geminiApiKey: '' });
    }

    const mergedSettings = {
      ...DEFAULT_SETTINGS,
      ...diskSettings,
      whitelistExtensions: mergeWhitelistExtensions(diskSettings.whitelistExtensions),
      geminiApiKey: resolvedKey,
    };
    const cleanProjects = diskProjects.map((p) => ({ ...p, is_playing: false }));
    localStorage.setItem(TAURI_PROJECTS_STORAGE_KEY, JSON.stringify(cleanProjects));
    if (diskProjects.some((p) => p.is_playing)) {
      persistUiStateToDisk('projects.json', cleanProjects);
    }
    localStorage.setItem(
      SETTINGS_STORAGE_KEY,
      JSON.stringify({ ...mergedSettings, geminiApiKey: '' }),
    );
    localStorage.setItem(ACTIVITY_LOG_KEY, JSON.stringify(diskActivity));
    localStorage.setItem(IGNORED_ROOTS_KEY, JSON.stringify(diskIgnored));

    return {
      projects: cleanProjects,
      settings: mergedSettings,
      activityLog: diskActivity,
    };
  },

  async getRuntimeInfo(): Promise<RuntimeInfo> {
    if (isTauriRuntime()) {
      return invoke<RuntimeInfo>('get_runtime_info');
    }
    return {
      mode: 'portable',
      service_connected: false,
      journal_path: 'Browser Mock',
      symlink_privilege_ok: mockSymlinkOk,
    };
  },

  async discoverInstalledGames(): Promise<DiscoveredGame[]> {
    if (isTauriRuntime()) {
      return invoke<DiscoveredGame[]>('discover_installed_games');
    }
    return [
      {
        name: 'Cyberpunk 2077',
        root_path: 'D:\\SteamLibrary\\steamapps\\common\\Cyberpunk 2077',
        launcher: 'Steam',
      },
    ];
  },

  async openDeveloperSettings(): Promise<void> {
    if (isTauriRuntime()) {
      await invoke('open_developer_settings');
    }
  },

  async getDashboardStats(): Promise<DashboardStats> {
    const settings = loadSettings();
    if (isTauriRuntime()) {
      return invoke<DashboardStats>('get_dashboard_stats', {
        ssdCachePath: settings.ssdCachePath,
        ssdQuotaGb: settings.maxQuotaGb,
      });
    }
    const projects = loadMockProjects();
    const boosted = projects.filter((p) => p.status === 'BoostedOnSsd');
    const ssdUsed = boosted.reduce((acc, p) => acc + p.tiered_size_bytes, 0);
    return {
      hdd_total_bytes: 2 * TB,
      hdd_free_bytes: 820 * GB,
      ssd_quota_bytes: settings.maxQuotaGb * GB,
      ssd_used_bytes: ssdUsed,
      tbw_bytes: mockTbwBytes,
      active_boosted_projects: boosted.length,
      symlink_privilege_ok: mockSymlinkOk,
    };
  },

  async getStorageDrives(forceRescan = false): Promise<StorageDriveInfo[]> {
    if (isTauriRuntime()) {
      return invoke<StorageDriveInfo[]>('get_storage_drives', { forceRescan });
    }
    return [
      {
        name: 'System NVMe',
        mount_point: 'C:\\',
        kind: 'SSD',
        bus_type: 'NVMe',
        hardware_label: 'NVMe SSD',
        model: 'Samsung SSD 980 PRO 1TB',
        speed_tier: 1,
        file_system: 'NTFS',
        total_bytes: 500 * GB,
        available_bytes: 210 * GB,
      },
      {
        name: 'Games HDD',
        mount_point: 'D:\\',
        kind: 'HDD',
        bus_type: 'SATA',
        hardware_label: 'SATA HDD',
        model: 'WDC WD20EZBX 2TB',
        speed_tier: 4,
        file_system: 'NTFS',
        total_bytes: 2 * TB,
        available_bytes: 820 * GB,
      },
      {
        name: 'External USB SSD',
        mount_point: 'E:\\',
        kind: 'SSD',
        bus_type: 'USB',
        hardware_label: 'USB SSD',
        model: 'SanDisk Extreme Portable SSD',
        speed_tier: 3,
        file_system: 'NTFS',
        total_bytes: 1 * TB,
        available_bytes: 410 * GB,
      },
    ];
  },

  async benchmarkDrive(targetDir: string): Promise<DriveBenchmarkResult> {
    if (isTauriRuntime()) {
      return invoke<DriveBenchmarkResult>('benchmark_drive', { targetDir });
    }
    await new Promise((r) => setTimeout(r, 350));
    const isSsd = targetDir.toUpperCase().startsWith('C:');
    return {
      path: targetDir,
      size_mb: 64,
      write_mb_s: isSsd ? 1850 : 128,
      read_mb_s: isSsd ? 3240 : 146,
    };
  },

  async checkSymlinkPrivilege(): Promise<boolean> {
    if (isTauriRuntime()) {
      return invoke<boolean>('check_symlink_privilege');
    }
    return mockSymlinkOk;
  },

  setMockSymlinkPrivilege(ok: boolean): void {
    mockSymlinkOk = ok;
  },

  async getRecoveryStatus(): Promise<RecoveryStatus> {
    if (isTauriRuntime()) {
      return invoke<RecoveryStatus>('get_recovery_status');
    }
    return {
      status: 'clean',
      incomplete_found: 0,
      rolled_back: 0,
      completed: 0,
      last_checked_at: Math.floor(Date.now() / 1000),
      sample_error_log: mockSymlinkOk
        ? 'SQLite WAL journal verified: 0 incomplete transactions at startup.'
        : 'CreateSymbolicLinkW failed with ERROR_PRIVILEGE_NOT_HELD (1314): A required privilege is not held by the client.',
    };
  },

  async getProjects(): Promise<ProjectItem[]> {
    return loadMockProjects();
  },

  async boostSingleFile(project: ProjectItem, relativePath: string): Promise<number> {
    const settings = loadSettings();
    if (isTauriRuntime()) {
      return invoke<number>('boost_single_file', {
        projectRoot: project.root_path,
        relativePath,
        ssdCacheRoot: settings.ssdCachePath,
        quotaBytes: settings.maxQuotaGb * GB,
      });
    }
    return 0;
  },

  async restoreSingleFile(project: ProjectItem, relativePath: string): Promise<number> {
    const settings = loadSettings();
    if (isTauriRuntime()) {
      return invoke<number>('restore_single_file', {
        projectRoot: project.root_path,
        relativePath,
        ssdCacheRoot: settings.ssdCachePath,
      });
    }
    return 0;
  },

  async listAssetFolders(project: ProjectItem): Promise<AssetFolderInfo[]> {
    const settings = loadSettings();
    if (isTauriRuntime()) {
      return invoke<AssetFolderInfo[]>('list_asset_folders', {
        projectRoot: project.root_path,
        config: buildScanConfig(settings, project.min_file_size_mb),
      });
    }
    return [];
  },

  async boostFolderJunction(project: ProjectItem, relativeDir: string): Promise<number> {
    const settings = loadSettings();
    if (isTauriRuntime()) {
      return invoke<number>('boost_folder_junction', {
        projectRoot: project.root_path,
        relativeDir,
        ssdCacheRoot: settings.ssdCachePath,
        quotaBytes: settings.maxQuotaGb * GB,
      });
    }
    return 0;
  },

  async restoreFolderJunction(project: ProjectItem, relativeDir: string): Promise<number> {
    const settings = loadSettings();
    if (isTauriRuntime()) {
      return invoke<number>('restore_folder_junction', {
        projectRoot: project.root_path,
        relativeDir,
        ssdCacheRoot: settings.ssdCachePath,
      });
    }
    return 0;
  },

  async openFolder(path: string): Promise<void> {
    if (isTauriRuntime()) {
      await invoke('open_folder', { path });
    }
  },

  async optimizeHddDrive(mountPoint: string): Promise<string> {
    if (isTauriRuntime()) {
      return invoke<string>('optimize_hdd_drive', { driveLetter: mountPoint });
    }
    return `Optimized drive ${mountPoint} (preview)`;
  },

  async cancelProjectOperation(projectRoot: string): Promise<void> {
    if (isTauriRuntime()) {
      await invoke('cancel_project_operation', { projectRoot });
    }
  },

  async scanFolder(rootPath: string, minSizeMbOverride?: number): Promise<ScannedAsset[]> {
    const settings = loadSettings();
    const effectiveSettings =
      minSizeMbOverride !== undefined
        ? { ...settings, minFileSizeMb: minSizeMbOverride }
        : settings;
    if (isTauriRuntime()) {
      return invoke<ScannedAsset[]>('scan_folder', {
        root: rootPath,
        config: buildScanConfig(effectiveSettings),
      });
    }

    const lower = rootPath.toLowerCase();
    if (lower.includes('video') || lower.includes('edit') || lower.includes('premiere') || lower.includes('resolve')) {
      return [
        {
          path: `${rootPath}\\Raw_Footage\\A001_C004.braw`,
          relative_path: 'Raw_Footage\\A001_C004.braw',
          size_bytes: 4.8 * GB,
          extension: '.braw',
          status: 'OnHdd',
        },
        {
          path: `${rootPath}\\Raw_Footage\\A001_C005.braw`,
          relative_path: 'Raw_Footage\\A001_C005.braw',
          size_bytes: 3.6 * GB,
          extension: '.braw',
          status: 'OnHdd',
        },
        {
          path: `${rootPath}\\Proxies\\Scene01_4K.mov`,
          relative_path: 'Proxies\\Scene01_4K.mov',
          size_bytes: 1.9 * GB,
          extension: '.mov',
          status: 'OnHdd',
        },
        {
          path: `${rootPath}\\Audio\\Master_Mix.wav`,
          relative_path: 'Audio\\Master_Mix.wav',
          size_bytes: 420 * 1024 * 1024,
          extension: '.wav',
          status: 'OnHdd',
        },
      ];
    }

    return [
      {
        path: `${rootPath}\\Game\\Content\\Paks\\pakchunk0-Windows.pak`,
        relative_path: 'Game\\Content\\Paks\\pakchunk0-Windows.pak',
        size_bytes: 8.4 * GB,
        extension: '.pak',
        status: 'OnHdd',
      },
      {
        path: `${rootPath}\\Game\\Content\\Paks\\pakchunk1-Windows.ucas`,
        relative_path: 'Game\\Content\\Paks\\pakchunk1-Windows.ucas',
        size_bytes: 5.2 * GB,
        extension: '.ucas',
        status: 'OnHdd',
      },
      {
        path: `${rootPath}\\Game\\Content\\Paks\\pakchunk1-Windows.utoc`,
        relative_path: 'Game\\Content\\Paks\\pakchunk1-Windows.utoc',
        size_bytes: 280 * 1024 * 1024,
        extension: '.utoc',
        status: 'OnHdd',
      },
    ];
  },

  async addProject(project: ProjectItem): Promise<ProjectItem[]> {
    const projects = loadMockProjects();
    const updated = [project, ...projects.filter((p) => p.id !== project.id)];
    saveMockProjects(updated);
    return updated;
  },

  async removeProject(projectId: string): Promise<ProjectItem[]> {
    const existing = loadMockProjects();
    const target = existing.find((p) => p.id === projectId);
    if (isTauriRuntime() && target) {
      const settings = loadSettings();
      await invoke<number>('cleanup_uninstalled_project_cache', {
        projectRoot: target.root_path,
        ssdCacheDir: settings.ssdCachePath,
      }).catch(() => 0);
    }
    const updated = existing.filter((p) => p.id !== projectId);
    saveMockProjects(updated);
    return updated;
  },

  async togglePinProject(projectId: string): Promise<ProjectItem[]> {
    const updated = loadMockProjects().map((p) =>
      p.id === projectId ? { ...p, pinned: !p.pinned } : p,
    );
    saveMockProjects(updated);
    return updated;
  },

  async toggleAutoBoostProject(projectId: string): Promise<ProjectItem[]> {
    const updated = loadMockProjects().map((p) =>
      p.id === projectId
        ? { ...p, auto_boost_on_exit: !p.auto_boost_on_exit }
        : p,
    );
    saveMockProjects(updated);
    return updated;
  },

  syncProjectDiskState(
    projectId: string,
    ssdBytes: number,
    totalBytes: number,
    assetCount: number,
  ): ProjectItem[] {
    const updated = loadMockProjects().map((p) => {
      if (p.id !== projectId) return p;
      const pct = totalBytes > 0 ? Math.min(100, (ssdBytes / totalBytes) * 100) : 0;
      const nextStatus: TierStatus =
        ssdBytes > 0
          ? 'BoostedOnSsd'
          : p.status === 'BoostedOnSsd'
            ? 'OnHdd'
            : p.status;
      return {
        ...p,
        status: nextStatus,
        tiered_size_bytes: ssdBytes,
        total_size_bytes: totalBytes,
        asset_count: assetCount,
        boost_coverage_pct: pct,
      };
    });
    saveMockProjects(updated);
    return updated;
  },

  async updateProjectThreshold(projectId: string, minFileSizeMb: number): Promise<ProjectItem[]> {
    const projects = loadMockProjects();
    const target = projects.find((p) => p.id === projectId);
    let nextCount = target?.asset_count ?? 0;
    let nextTotal = target?.total_size_bytes ?? 0;
    if (target && isTauriRuntime()) {
      const settings = loadSettings();
      const assets = await invoke<ScannedAsset[]>('scan_folder', {
        root: target.root_path,
        config: buildScanConfig(settings, minFileSizeMb),
      });
      nextCount = assets.length;
      nextTotal = assets.reduce((acc, a) => acc + a.size_bytes, 0);
    }
    const updated = projects.map((p) =>
      p.id === projectId
        ? {
            ...p,
            min_file_size_mb: minFileSizeMb,
            asset_count: nextCount,
            total_size_bytes: nextTotal,
          }
        : p,
    );
    saveMockProjects(updated);
    return updated;
  },

  async prewarmProjectToRam(projectId: string): Promise<PrewarmResult> {
    const target = loadMockProjects().find((p) => p.id === projectId);
    if (!target) {
      throw new Error('Project not found');
    }
    if (isTauriRuntime()) {
      const settings = loadSettings();
      return invoke<PrewarmResult>('prewarm_project_to_ram', {
        projectRoot: target.root_path,
        config: buildScanConfig(settings, target.min_file_size_mb),
      });
    }
    await new Promise((r) => setTimeout(r, 450));
    return {
      files_warmed: target.asset_count,
      bytes_warmed: Math.min(target.total_size_bytes, 4 * GB),
      shader_files_warmed: 0,
      shader_bytes_warmed: 0,
      available_ram_before_bytes: 18 * GB,
      ram_budget_bytes: 8 * GB,
      skipped_due_to_ram_limit: false,
    };
  },

  async getLiveSystemMonitor(): Promise<LiveSystemMonitor> {
    if (isTauriRuntime()) {
      return invoke<LiveSystemMonitor>('get_live_system_monitor');
    }
    return {
      total_ram_bytes: 32 * GB,
      used_ram_bytes: 18 * GB,
      available_ram_bytes: 14 * GB,
      standby_cache_bytes: 6 * GB,
      disk_read_bytes_per_sec: 42 * 1024 * 1024,
      disk_write_bytes_per_sec: 8 * 1024 * 1024,
    };
  },

  async clearStandbyRam(): Promise<ClearStandbyResult> {
    if (isTauriRuntime()) {
      return invoke<ClearStandbyResult>('clear_standby_ram');
    }
    return {
      standby_before_bytes: 6 * GB,
      standby_after_bytes: 512 * 1024 * 1024,
      freed_bytes: 5.5 * GB,
    };
  },

  async getShaderCacheHealth(): Promise<ShaderCacheEntry[]> {
    if (isTauriRuntime()) {
      return invoke<ShaderCacheEntry[]>('get_shader_cache_health');
    }
    return [
      {
        name: 'NVIDIA DXCache',
        path: 'C:\\Users\\demo\\AppData\\Local\\NVIDIA\\DXCache',
        exists: true,
        size_bytes: 680 * 1024 * 1024,
        drive_letter: 'C:',
        on_ssd: true,
      },
      {
        name: 'DirectX Shader Cache',
        path: 'C:\\Users\\demo\\AppData\\Local\\D3DSCache',
        exists: true,
        size_bytes: 120 * 1024 * 1024,
        drive_letter: 'C:',
        on_ssd: true,
      },
    ];
  },

  async validateCacheIntegrity(): Promise<CacheValidationReport> {
    if (isTauriRuntime()) {
      return invoke<CacheValidationReport>('validate_cache_integrity');
    }
    return {
      checked_count: 0,
      healthy_count: 0,
      patched_count: 0,
      broken_count: 0,
      modified_count: 0,
      cleaned_bytes: 0,
      items: [],
    };
  },

  async syncWatcherState(
    projects: ProjectItem[],
    settings: AppSettings,
    drives: StorageDriveInfo[] = [],
  ): Promise<void> {
    if (!isTauriRuntime()) return;
    const payload = projects.map((p) => {
      const rootLower = p.root_path.toLowerCase();
      const matchedDrive = drives.find((d) =>
        rootLower.startsWith(d.mount_point.toLowerCase()),
      );
      const onHdd = matchedDrive
        ? matchedDrive.kind !== 'SSD'
        : !rootLower.startsWith('c:');
      return {
        id: p.id,
        name: p.name,
        root_path: p.root_path,
        pinned: Boolean(p.pinned),
        auto_boost_on_exit: Boolean(p.auto_boost_on_exit),
        on_hdd: onHdd,
        boosted_bytes: Math.round(p.tiered_size_bytes || 0),
        total_size_bytes: Math.round(p.total_size_bytes || 0),
      };
    });
    await invoke('sync_watcher_state', {
      projects: payload,
      ignoredRoots: loadIgnoredRoots(),
      autoBoostOnExit: settings.autoBoostOnExit ?? false,
      autoWatcherEnabled: settings.autoWatcherEnabled ?? true,
      ssdCacheDir: settings.ssdCachePath,
      ssdQuotaBytes: Math.round(settings.maxQuotaGb * GB),
      lruCooldownHours: settings.lruCooldownHours,
    });
  },

  async openLogFolder(): Promise<string> {
    if (isTauriRuntime()) {
      return invoke<string>('open_log_folder');
    }
    return 'Browser mock mode (no disk log file)';
  },

  async minimizeToTray(): Promise<void> {
    if (isTauriRuntime()) {
      await invoke('minimize_to_tray');
    }
  },

  async quitApp(): Promise<void> {
    if (isTauriRuntime()) {
      await invoke('quit_app');
    }
  },

  async getAutoStart(): Promise<boolean> {
    if (isTauriRuntime()) {
      return invoke<boolean>('get_auto_start');
    }
    return false;
  },

  async setAutoStart(enabled: boolean): Promise<void> {
    if (isTauriRuntime()) {
      await invoke('set_auto_start', { enabled });
    }
  },

  async boostProject(projectId: string): Promise<ProjectItem[]> {
    const projects = loadMockProjects();
    const target = projects.find((p) => p.id === projectId);
    if (!target) return projects;

    let boostBytes = target.tiered_size_bytes > 0
      ? target.tiered_size_bytes
      : Math.min(target.total_size_bytes * 0.35, 16 * GB);
    let coveragePct = 100;

    if (isTauriRuntime()) {
      const settings = loadSettings();
      const res = await invoke<BoostProjectResult>('boost_project', {
        projectRoot: target.root_path,
        ssdCacheRoot: settings.ssdCachePath,
        config: buildScanConfig(settings, target.min_file_size_mb),
        quotaBytes: Math.round(settings.maxQuotaGb * GB),
      });
      boostBytes = res.copied_bytes;
      coveragePct = res.coverage_pct;
    } else {
      await new Promise((r) => setTimeout(r, 650));
    }

    mockTbwBytes += boostBytes;

    const updated = projects.map((p) =>
      p.id === projectId
        ? {
            ...p,
            status: boostBytes > 0 ? ('BoostedOnSsd' as TierStatus) : ('OnHdd' as TierStatus),
            tiered_size_bytes: boostBytes,
            boost_coverage_pct: coveragePct,
            cache_status: 'healthy' as const,
            last_accessed: Math.floor(Date.now() / 1000),
          }
        : p,
    );
    saveMockProjects(updated);
    return updated;
  },

  async restoreProject(projectId: string): Promise<ProjectItem[]> {
    const projects = loadMockProjects();
    const target = projects.find((p) => p.id === projectId);
    if (!target) return projects;

    if (isTauriRuntime()) {
      const settings = loadSettings();
      await invoke('restore_project', {
        projectRoot: target.root_path,
        ssdCacheRoot: settings.ssdCachePath,
        config: buildScanConfig(settings, target.min_file_size_mb),
      });
    } else {
      await new Promise((r) => setTimeout(r, 550));
    }

    const updated = projects.map((p) =>
      p.id === projectId
        ? {
            ...p,
            status: 'OnHdd' as TierStatus,
            tiered_size_bytes: 0,
            boost_coverage_pct: 0,
            last_accessed: Math.floor(Date.now() / 1000),
          }
        : p,
    );
    saveMockProjects(updated);
    return updated;
  },

  async compressProject(projectId: string, algo: CompressionAlgo): Promise<ProjectItem[]> {
    const projects = loadMockProjects();
    const target = projects.find((p) => p.id === projectId);
    if (!target) return projects;

    let realSavedBytes: number | null = null;
    if (isTauriRuntime()) {
      const settings = loadSettings();
      const res = await invoke<{
        compressed_count: number;
        original_bytes: number;
        compressed_bytes: number;
        saved_bytes: number;
      }>('compress_project', {
        projectRoot: target.root_path,
        algo,
        config: buildScanConfig(settings, target.min_file_size_mb),
      });
      if (res.compressed_count === 0 && algo !== 'None') {
        return projects;
      }
      realSavedBytes = res.saved_bytes;
    } else {
      await new Promise((r) => setTimeout(r, 450));
    }

    const updated = projects.map((p) =>
      p.id === projectId
        ? {
            ...p,
            status: algo === 'None' ? ('OnHdd' as TierStatus) : ({ Compressed: algo } as TierStatus),
            tiered_size_bytes: 0,
            compression_saved_bytes:
              algo === 'None' ? 0 : (realSavedBytes ?? p.total_size_bytes * 0.24),
          }
        : p,
    );
    saveMockProjects(updated);
    return updated;
  },

  async getRamDiskStatus(): Promise<RamDiskStatus> {
    if (isTauriRuntime()) {
      return invoke<RamDiskStatus>('get_ramdisk_status');
    }
    return { ...mockRamDisk };
  },

  async mountRamDisk(config: RamDiskConfig): Promise<RamDiskStatus> {
    if (isTauriRuntime()) {
      return invoke<RamDiskStatus>('mount_ramdisk', { config });
    }
    await new Promise((r) => setTimeout(r, 500));
    const clampedSize = Math.min(config.size_mb, mockRamDisk.max_allowed_mb);
    mockRamDisk = {
      ...mockRamDisk,
      mounted: true,
      mount_point: config.mount_point,
      size_mb: clampedSize,
      used_mb: Math.round(clampedSize * 0.18),
      last_synced_at: Math.floor(Date.now() / 1000),
    };
    return { ...mockRamDisk };
  },

  async syncRamDisk(mountPoint: string, backupDir: string): Promise<RamDiskStatus> {
    if (isTauriRuntime()) {
      return invoke<RamDiskStatus>('sync_ramdisk', { mountPoint, backupDir });
    }
    await new Promise((r) => setTimeout(r, 400));
    mockRamDisk = {
      ...mockRamDisk,
      last_synced_at: Math.floor(Date.now() / 1000),
    };
    return { ...mockRamDisk };
  },

  async unmountRamDisk(mountPoint: string, backupDir?: string): Promise<RamDiskStatus> {
    if (isTauriRuntime()) {
      return invoke<RamDiskStatus>('unmount_ramdisk', { mountPoint, backupDir });
    }
    await new Promise((r) => setTimeout(r, 400));
    mockRamDisk = {
      ...mockRamDisk,
      mounted: false,
      mount_point: null,
      size_mb: 0,
      used_mb: 0,
      last_synced_at: Math.floor(Date.now() / 1000),
    };
    return { ...mockRamDisk };
  },
};
