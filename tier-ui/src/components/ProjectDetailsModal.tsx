import { useCallback, useEffect, useMemo, useState } from 'react';
import {
  X,
  FolderOpen,
  RefreshCw,
  Search,
  Zap,
  RotateCcw,
  Loader2,
  ChevronLeft,
  ChevronRight,
  HardDrive,
  AlertTriangle,
} from 'lucide-react';
import {
  backend,
  formatBytes,
  formatRelativeTime,
  type ActivityLogItem,
  type AppSettings,
  type AssetFolderInfo,
  type ProjectItem,
  type ScannedAsset,
} from '../lib/backend';

interface ProjectDetailsModalProps {
  project: ProjectItem;
  settings: AppSettings;
  onClose: () => void;
  onFileChanged: () => void;
  onBoostAllProject?: (id: string) => Promise<void>;
  onRestoreAllProject?: (id: string) => Promise<void>;
  onSyncDiskState?: (ssdBytes: number, totalBytes: number, assetCount: number) => void;
  onAppendActivity?: (entry: Omit<ActivityLogItem, 'id' | 'timestamp'>) => void;
}

type StatusFilter = 'all' | 'ssd' | 'hdd';

const PAGE_SIZE = 10;

function folderBasename(p: string): string {
  const trimmed = p.replace(/[\\/]+$/, '');
  const idx = Math.max(trimmed.lastIndexOf('\\'), trimmed.lastIndexOf('/'));
  return idx >= 0 ? trimmed.slice(idx + 1) : trimmed;
}

export function ProjectDetailsModal({
  project,
  settings,
  onClose,
  onFileChanged,
  onBoostAllProject,
  onRestoreAllProject,
  onSyncDiskState,
  onAppendActivity,
}: ProjectDetailsModalProps) {
  const isTh = settings.language === 'th';
  const [assets, setAssets] = useState<ScannedAsset[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [filter, setFilter] = useState<StatusFilter>('all');
  const [search, setSearch] = useState('');
  const [page, setPage] = useState(1);
  const [busyRelPath, setBusyRelPath] = useState<string | null>(null);
  const [bulkBusy, setBulkBusy] = useState<'boost' | 'restore' | null>(null);
  const [chkWarningOpen, setChkWarningOpen] = useState(false);
  const [viewMode, setViewMode] = useState<'files' | 'folders'>('files');
  const [folders, setFolders] = useState<AssetFolderInfo[]>([]);
  const [foldersLoading, setFoldersLoading] = useState(false);
  const [busyFolderDir, setBusyFolderDir] = useState<string | null>(null);

  const ssdGameCacheDir = useMemo(() => {
    const base = settings.ssdCachePath.replace(/[\\/]+$/, '');
    const rawName = folderBasename(project.root_path) || project.name;
    const gameName = rawName.replace(/[<>:"/\\|?*]/g, '_');
    return `${base}\\${gameName}`;
  }, [settings.ssdCachePath, project.root_path, project.name]);

  const loadAssets = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const list = await backend.scanFolder(project.root_path, project.min_file_size_mb);
      setAssets(list);
      const nextTotal = list.reduce((acc, a) => acc + a.size_bytes, 0);
      const nextSsd = list
        .filter((a) => a.status === 'BoostedOnSsd')
        .reduce((acc, a) => acc + a.size_bytes, 0);
      onSyncDiskState?.(nextSsd, nextTotal, list.length);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, [project.root_path, project.min_file_size_mb]);

  useEffect(() => {
    void loadAssets();
  }, [loadAssets]);

  const loadFolders = useCallback(async () => {
    setFoldersLoading(true);
    setError(null);
    try {
      const list = await backend.listAssetFolders(project);
      setFolders(list);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setFoldersLoading(false);
    }
  }, [project]);

  useEffect(() => {
    if (viewMode === 'folders') {
      void loadFolders();
    }
  }, [viewMode, loadFolders]);

  const handleBoostFolder = async (folder: AssetFolderInfo) => {
    setBusyFolderDir(folder.relative_dir);
    setError(null);
    try {
      const bytes = await backend.boostFolderJunction(project, folder.relative_dir);
      onAppendActivity?.({
        action: 'copy_ssd',
        title: `Junction folder to SSD · ${project.name}`,
        detail: `${folder.relative_dir} (${formatBytes(bytes || folder.total_bytes)})`,
      });
      await loadFolders();
      await loadAssets();
      onFileChanged();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyFolderDir(null);
    }
  };

  const handleRestoreFolder = async (folder: AssetFolderInfo) => {
    setBusyFolderDir(folder.relative_dir);
    setError(null);
    try {
      const bytes = await backend.restoreFolderJunction(project, folder.relative_dir);
      onAppendActivity?.({
        action: 'restore_hdd',
        title: `Restored junction folder · ${project.name}`,
        detail: `${folder.relative_dir} (${formatBytes(bytes || folder.total_bytes)})`,
      });
      await loadFolders();
      await loadAssets();
      onFileChanged();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyFolderDir(null);
    }
  };

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose();
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [onClose]);

  const ssdAssets = useMemo(
    () => assets.filter((a) => a.status === 'BoostedOnSsd'),
    [assets]
  );
  const hddAssets = useMemo(
    () => assets.filter((a) => a.status !== 'BoostedOnSsd'),
    [assets]
  );

  const totalBytes = useMemo(
    () => assets.reduce((acc, a) => acc + a.size_bytes, 0),
    [assets]
  );
  const ssdBytes = useMemo(
    () => ssdAssets.reduce((acc, a) => acc + a.size_bytes, 0),
    [ssdAssets]
  );
  const ssdPct = totalBytes > 0 ? Math.min(100, (ssdBytes / totalBytes) * 100) : 0;

  const filteredAssets = useMemo(() => {
    const q = search.trim().toLowerCase();
    return assets.filter((a) => {
      if (filter === 'ssd' && a.status !== 'BoostedOnSsd') return false;
      if (filter === 'hdd' && a.status === 'BoostedOnSsd') return false;
      if (q && !a.relative_path.toLowerCase().includes(q)) return false;
      return true;
    });
  }, [assets, filter, search]);

  const totalPages = Math.max(1, Math.ceil(filteredAssets.length / PAGE_SIZE));
  const safePage = Math.min(page, totalPages);
  const pagedAssets = filteredAssets.slice(
    (safePage - 1) * PAGE_SIZE,
    safePage * PAGE_SIZE
  );

  useEffect(() => {
    setPage(1);
  }, [filter, search]);

  useEffect(() => {
    if (page > totalPages) setPage(totalPages);
  }, [page, totalPages]);

  const handleCopyFile = async (asset: ScannedAsset) => {
    setBusyRelPath(asset.relative_path);
    setError(null);
    try {
      const copied = await backend.boostSingleFile(project, asset.relative_path);
      onAppendActivity?.({
        action: 'copy_ssd',
        title: `Copied file to SSD · ${project.name}`,
        detail: `${asset.relative_path} (${formatBytes(copied || asset.size_bytes)})`,
      });
      await loadAssets();
      onFileChanged();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyRelPath(null);
    }
  };

  const handleRestoreFile = async (asset: ScannedAsset) => {
    setBusyRelPath(asset.relative_path);
    setError(null);
    try {
      const restored = await backend.restoreSingleFile(project, asset.relative_path);
      onAppendActivity?.({
        action: 'restore_hdd',
        title: `Restored file to HDD · ${project.name}`,
        detail: `${asset.relative_path} (${formatBytes(restored || asset.size_bytes)})`,
      });
      await loadAssets();
      onFileChanged();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyRelPath(null);
    }
  };

  const handleOpenFolder = async (dir: string) => {
    setError(null);
    try {
      await backend.openFolder(dir);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-[var(--bg-backdrop)] p-4 backdrop-blur-[1px]"
      onClick={onClose}
      role="dialog"
      aria-modal="true"
      aria-labelledby="project-details-title"
    >
      <div
        className="flex max-h-[86vh] w-full max-w-4xl flex-col overflow-hidden rounded-xl border border-[var(--border-hairline)] bg-[var(--bg-surface)] shadow-xl"
        onClick={(e) => e.stopPropagation()}
      >
        {/* Header */}
        <div className="flex items-start justify-between gap-4 border-b border-[var(--border-hairline)] p-5">
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-2">
              <h2
                id="project-details-title"
                className="truncate text-base font-semibold text-[var(--text-primary)]"
              >
                {project.name}
              </h2>
              {project.detected_engine && project.detected_engine !== 'Unknown' && (
                <span className="rounded border border-[var(--border-hairline)] bg-[var(--bg-canvas)] px-1.5 py-0.5 font-mono text-[10px] text-[var(--text-secondary)]">
                  {project.detected_engine}
                </span>
              )}
              <span className="font-mono text-xs text-[var(--text-muted)]">
                {isTh ? 'เล่นล่าสุด:' : 'Last played:'}{' '}
                {formatRelativeTime(project.last_played_at ?? project.last_accessed)}
              </span>
            </div>
            <p className="mt-1 truncate font-mono text-xs text-[var(--text-muted)]">
              HDD: {project.root_path}
            </p>
            <p className="truncate font-mono text-xs text-[var(--text-muted)]">
              SSD: {ssdGameCacheDir}
            </p>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="Close"
            className="rounded-lg p-1.5 text-[var(--text-muted)] transition-colors hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]"
          >
            <X className="h-4 w-4" strokeWidth={1.5} />
          </button>
        </div>

        {/* Summary & Quick Actions */}
        <div className="border-b border-[var(--border-hairline)] bg-[var(--bg-canvas)] px-5 py-3.5">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="min-w-[240px] flex-1">
              <div className="flex items-center justify-between font-mono text-xs tabular-nums">
                <span className="text-[var(--text-secondary)]">
                  {isTh ? 'คัดลอกขึ้น SSD แล้ว' : 'On SSD Cache'}:{' '}
                  <strong className="text-[var(--text-primary)]">
                    {ssdAssets.length} / {assets.length}
                  </strong>{' '}
                  {isTh ? 'ไฟล์' : 'files'}
                </span>
                <span className="text-[var(--accent-amber-text)]">
                  {formatBytes(ssdBytes)} / {formatBytes(totalBytes)} ({ssdPct.toFixed(0)}%)
                </span>
              </div>
              <div className="mt-1.5 h-1.5 w-full overflow-hidden rounded-sm bg-[var(--bg-track)]">
                <div
                  className="h-full bg-amber-500 transition-all"
                  style={{ width: `${ssdPct}%` }}
                />
              </div>
            </div>

            <div className="flex flex-wrap items-center gap-2">
              {ssdAssets.length > 0 && onRestoreAllProject && (
                <button
                  type="button"
                  disabled={loading || bulkBusy !== null || busyRelPath !== null}
                  onClick={async () => {
                    setBulkBusy('restore');
                    setError(null);
                    try {
                      await onRestoreAllProject(project.id);
                      await loadAssets();
                      onFileChanged();
                    } catch (err) {
                      setError(err instanceof Error ? err.message : String(err));
                    } finally {
                      setBulkBusy(null);
                    }
                  }}
                  className="inline-flex h-7 items-center gap-1.5 rounded-md border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-2.5 text-xs font-medium text-[var(--text-primary)] transition-colors hover:bg-[var(--bg-hover)] disabled:opacity-50"
                >
                  {bulkBusy === 'restore' ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" strokeWidth={1.5} />
                  ) : (
                    <RotateCcw className="h-3.5 w-3.5" strokeWidth={1.5} />
                  )}
                  {isTh
                    ? `คืนทั้งหมดกลับ HDD (${ssdAssets.length})`
                    : `Restore all (${ssdAssets.length})`}
                </button>
              )}
              {hddAssets.length > 0 && onBoostAllProject && (
                <button
                  type="button"
                  disabled={loading || bulkBusy !== null || busyRelPath !== null}
                  onClick={async () => {
                    const hasChk = hddAssets.some(
                      (a) => a.extension.toLowerCase() === '.chk' || a.relative_path.toLowerCase().endsWith('.chk'),
                    );
                    if (hasChk) {
                      setChkWarningOpen(true);
                      return;
                    }
                    setBulkBusy('boost');
                    setError(null);
                    try {
                      await onBoostAllProject(project.id);
                      await loadAssets();
                      onFileChanged();
                    } catch (err) {
                      setError(err instanceof Error ? err.message : String(err));
                    } finally {
                      setBulkBusy(null);
                    }
                  }}
                  className="inline-flex h-7 items-center gap-1.5 rounded-md bg-[var(--btn-primary-bg)] px-2.5 text-xs font-medium text-[var(--btn-primary-text)] transition-colors hover:bg-[var(--btn-primary-hover)] disabled:opacity-50"
                >
                  {bulkBusy === 'boost' ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" strokeWidth={1.5} />
                  ) : (
                    <Zap className="h-3.5 w-3.5" strokeWidth={1.5} />
                  )}
                  {isTh
                    ? `คัดลอกทั้งหมดขึ้น SSD (${hddAssets.length})`
                    : `Copy all (${hddAssets.length})`}
                </button>
              )}
              <button
                type="button"
                onClick={() => void handleOpenFolder(project.root_path)}
                className="inline-flex h-7 items-center gap-1.5 rounded-md border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-2.5 text-xs text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]"
              >
                <FolderOpen className="h-3.5 w-3.5" strokeWidth={1.5} />
                {isTh ? 'เปิดโฟลเดอร์เกม' : 'Game folder'}
              </button>
              <button
                type="button"
                onClick={() => void handleOpenFolder(ssdGameCacheDir)}
                className="inline-flex h-7 items-center gap-1.5 rounded-md border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-2.5 text-xs text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]"
              >
                <HardDrive className="h-3.5 w-3.5" strokeWidth={1.5} />
                {isTh ? 'เปิดโฟลเดอร์ SSD' : 'SSD cache'}
              </button>
              <button
                type="button"
                onClick={() => void loadAssets()}
                disabled={loading}
                className="inline-flex h-7 items-center gap-1.5 rounded-md border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-2.5 text-xs text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] disabled:opacity-50"
              >
                <RefreshCw
                  className={`h-3.5 w-3.5 ${loading ? 'animate-spin' : ''}`}
                  strokeWidth={1.5}
                />
                {isTh ? 'รีเฟรช' : 'Refresh'}
              </button>
            </div>
          </div>

          {chkWarningOpen && (
            <div className="mt-3 flex flex-col gap-2 rounded-lg border border-amber-500/40 bg-amber-500/10 p-3 text-xs text-[var(--text-primary)]">
              <div className="flex items-start gap-2">
                <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-[var(--accent-amber-text)]" strokeWidth={1.5} />
                <span>
                  {isTh
                    ? 'เกมนี้ใช้ไฟล์นามสกุล .chk (Unity VFS) ซึ่งตัวตรวจความสมบูรณ์ของเกมบางเกมอาจเห็น Symlink เป็น 0 byte และเข้าเกมไม่ได้ แนะนำให้ใช้ "อุ่นไฟล์เข้า RAM" หรือ "บีบอัด XPRESS8K" แทน'
                    : 'This game uses .chk (Unity VFS) archives. Some integrity checkers treat NTFS file symlinks as 0 bytes and fail to launch. Consider Pre-warm RAM or XPRESS8K compression instead.'}
                </span>
              </div>
              <div className="flex justify-end gap-2">
                <button
                  type="button"
                  onClick={() => setChkWarningOpen(false)}
                  className="h-7 rounded-md border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-2.5 text-xs text-[var(--text-secondary)] hover:bg-[var(--bg-hover)]"
                >
                  {isTh ? 'ยกเลิก' : 'Cancel'}
                </button>
                <button
                  type="button"
                  onClick={async () => {
                    setChkWarningOpen(false);
                    if (!onBoostAllProject) return;
                    setBulkBusy('boost');
                    setError(null);
                    try {
                      await onBoostAllProject(project.id);
                      await loadAssets();
                      onFileChanged();
                    } catch (err) {
                      setError(err instanceof Error ? err.message : String(err));
                    } finally {
                      setBulkBusy(null);
                    }
                  }}
                  className="h-7 rounded-md bg-[var(--btn-primary-bg)] px-2.5 text-xs font-medium text-[var(--btn-primary-text)] hover:bg-[var(--btn-primary-hover)]"
                >
                  {isTh ? 'ยืนยันคัดลอกต่อ' : 'Proceed anyway'}
                </button>
              </div>
            </div>
          )}

          {error && (
            <div className="mt-3 flex items-start gap-2 rounded-lg border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-xs text-rose-500">
              <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" strokeWidth={1.5} />
              <span className="break-all">{error}</span>
            </div>
          )}
        </div>

        {/* View Mode + Filter & Search Bar */}
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--border-hairline)] px-5 py-3">
          <div className="flex flex-wrap items-center gap-1.5">
            <button
              type="button"
              onClick={() => setViewMode('files')}
              className={`h-7 rounded-md border px-2.5 text-xs font-medium transition-colors ${
                viewMode === 'files'
                  ? 'border-[var(--btn-primary-bg)] bg-[var(--btn-primary-bg)] text-[var(--btn-primary-text)]'
                  : 'border-[var(--border-hairline)] bg-[var(--bg-raised)] text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]'
              }`}
            >
              {isTh ? 'รายไฟล์' : 'Files'}
            </button>
            <button
              type="button"
              onClick={() => setViewMode('folders')}
              title={
                isTh
                  ? 'โหมดลิงก์ระดับโฟลเดอร์ (NTFS Junction) คงขนาดไฟล์จริงไว้สำหรับเกม Unity VFS (.chk)'
                  : 'NTFS Directory Junction mode preserves real file sizes for Unity VFS (.chk) games'
              }
              className={`h-7 rounded-md border px-2.5 text-xs font-medium transition-colors ${
                viewMode === 'folders'
                  ? 'border-[var(--btn-primary-bg)] bg-[var(--btn-primary-bg)] text-[var(--btn-primary-text)]'
                  : 'border-[var(--border-hairline)] bg-[var(--bg-raised)] text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]'
              }`}
            >
              {isTh ? 'โฟลเดอร์ (Junction)' : 'Folders (Junction)'}
            </button>
            {viewMode === 'files' && (
              <>
                <span className="mx-1 h-4 w-px bg-[var(--border-hairline)]" />
                {(
                  [
                    { id: 'all', label: `${isTh ? 'ทั้งหมด' : 'All'} (${assets.length})` },
                    { id: 'ssd', label: `${isTh ? 'บน SSD' : 'On SSD'} (${ssdAssets.length})` },
                    { id: 'hdd', label: `${isTh ? 'บน HDD' : 'On HDD'} (${hddAssets.length})` },
                  ] as const
                ).map((tab) => (
                  <button
                    key={tab.id}
                    type="button"
                    onClick={() => setFilter(tab.id)}
                    className={`h-7 rounded-md border px-2.5 font-mono text-xs transition-colors ${
                      filter === tab.id
                        ? 'border-[var(--btn-primary-bg)] bg-[var(--btn-primary-bg)] text-[var(--btn-primary-text)]'
                        : 'border-[var(--border-hairline)] bg-[var(--bg-raised)] text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]'
                    }`}
                  >
                    {tab.label}
                  </button>
                ))}
              </>
            )}
          </div>

          {viewMode === 'files' && (
            <div className="relative min-w-[200px] flex-1 sm:max-w-xs">
              <Search
                className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-[var(--text-muted)]"
                strokeWidth={1.5}
              />
              <input
                type="text"
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                placeholder={isTh ? 'ค้นหาชื่อไฟล์...' : 'Filter by filename...'}
                className="h-7 w-full rounded-md border border-[var(--border-hairline)] bg-[var(--bg-canvas)] pl-8 pr-2.5 text-xs text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:border-[var(--text-secondary)] focus:outline-none"
              />
            </div>
          )}
        </div>

        {/* File or Folder List */}
        <div className="flex-1 overflow-y-auto px-5 py-3">
          {viewMode === 'folders' ? (
            foldersLoading ? (
              <div className="flex items-center justify-center gap-2 py-12 text-xs text-[var(--text-muted)]">
                <Loader2 className="h-4 w-4 animate-spin" strokeWidth={1.5} />
                {isTh ? 'กำลังจัดกลุ่มโฟลเดอร์ Asset...' : 'Grouping asset folders...'}
              </div>
            ) : folders.length === 0 ? (
              <div className="rounded-lg border border-dashed border-[var(--border-hairline)] py-10 text-center text-xs text-[var(--text-muted)]">
                {isTh ? 'ไม่พบโฟลเดอร์ย่อยที่มีไฟล์ Asset' : 'No asset subdirectories found'}
              </div>
            ) : (
              <div className="divide-y divide-[var(--border-subtle)]">
                {folders.map((folder) => {
                  const isBusy = busyFolderDir === folder.relative_dir;
                  return (
                    <div
                      key={folder.relative_dir}
                      className="flex flex-col gap-2 py-2.5 sm:flex-row sm:items-center sm:justify-between"
                    >
                      <div className="min-w-0 flex-1">
                        <div className="flex items-center gap-2">
                          <span
                            className={`h-1.5 w-1.5 shrink-0 rounded-full ${
                              folder.is_junction ? 'bg-amber-500' : 'bg-[var(--text-muted)]'
                            }`}
                          />
                          <span
                            className="truncate font-mono text-xs text-[var(--text-primary)]"
                            title={folder.relative_dir}
                          >
                            {folder.relative_dir}
                          </span>
                        </div>
                        <div className="mt-0.5 flex items-center gap-2 pl-3.5 font-mono text-[11px] text-[var(--text-muted)]">
                          <span>{formatBytes(folder.total_bytes)}</span>
                          <span>·</span>
                          <span>
                            {folder.file_count} {isTh ? 'ไฟล์' : 'files'}
                          </span>
                          <span>·</span>
                          <span className={folder.is_junction ? 'text-[var(--accent-amber-text)]' : ''}>
                            {folder.is_junction
                              ? isTh
                                ? 'Junction บน SSD'
                                : 'Junction on SSD'
                              : isTh
                                ? 'อยู่บน HDD'
                                : 'On HDD'}
                          </span>
                        </div>
                      </div>
                      <div className="shrink-0 pl-3.5 sm:pl-0">
                        {folder.is_junction ? (
                          <button
                            type="button"
                            onClick={() => void handleRestoreFolder(folder)}
                            disabled={busyFolderDir !== null}
                            className="inline-flex h-7 items-center gap-1.5 rounded-md border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-2.5 text-xs font-medium text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] disabled:opacity-50"
                          >
                            {isBusy ? (
                              <Loader2 className="h-3 w-3 animate-spin" strokeWidth={1.5} />
                            ) : (
                              <RotateCcw className="h-3 w-3" strokeWidth={1.5} />
                            )}
                            {isBusy
                              ? isTh
                                ? 'กำลังคืน...'
                                : 'Restoring...'
                              : isTh
                                ? 'คืนโฟลเดอร์กลับ HDD'
                                : 'Restore folder'}
                          </button>
                        ) : (
                          <button
                            type="button"
                            onClick={() => void handleBoostFolder(folder)}
                            disabled={busyFolderDir !== null}
                            className="inline-flex h-7 items-center gap-1.5 rounded-md bg-[var(--btn-primary-bg)] px-2.5 text-xs font-medium text-[var(--btn-primary-text)] transition-colors hover:bg-[var(--btn-primary-hover)] disabled:opacity-50"
                          >
                            {isBusy ? (
                              <Loader2 className="h-3 w-3 animate-spin" strokeWidth={1.5} />
                            ) : (
                              <FolderOpen className="h-3 w-3" strokeWidth={1.5} />
                            )}
                            {isBusy
                              ? isTh
                                ? 'กำลังย้าย...'
                                : 'Moving...'
                              : isTh
                                ? 'ย้ายขึ้น SSD (Junction)'
                                : 'Move to SSD (Junction)'}
                          </button>
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>
            )
          ) : loading ? (
            <div className="flex items-center justify-center gap-2 py-12 text-xs text-[var(--text-muted)]">
              <Loader2 className="h-4 w-4 animate-spin" strokeWidth={1.5} />
              {isTh ? 'กำลังสแกนไฟล์ในโฟลเดอร์เกม...' : 'Scanning game assets...'}
            </div>
          ) : pagedAssets.length === 0 ? (
            <div className="rounded-lg border border-dashed border-[var(--border-hairline)] py-10 text-center text-xs text-[var(--text-muted)]">
              {isTh ? 'ไม่พบไฟล์ Asset ที่ตรงกับเงื่อนไข' : 'No matching asset files found'}
            </div>
          ) : (
            <div className="divide-y divide-[var(--border-subtle)]">
              {pagedAssets.map((asset) => {
                const onSsd = asset.status === 'BoostedOnSsd';
                const isBusy = busyRelPath === asset.relative_path;

                return (
                  <div
                    key={asset.relative_path}
                    className="flex flex-col gap-2 py-2.5 sm:flex-row sm:items-center sm:justify-between"
                  >
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-2">
                        <span
                          className={`h-1.5 w-1.5 shrink-0 rounded-full ${
                            onSsd ? 'bg-amber-500' : 'bg-[var(--text-muted)]'
                          }`}
                        />
                        <span
                          className="truncate font-mono text-xs text-[var(--text-primary)]"
                          title={asset.relative_path}
                        >
                          {asset.relative_path}
                        </span>
                      </div>
                      <div className="mt-0.5 flex items-center gap-2 pl-3.5 font-mono text-[11px] text-[var(--text-muted)]">
                        <span>{formatBytes(asset.size_bytes)}</span>
                        <span>·</span>
                        <span className={onSsd ? 'text-[var(--accent-amber-text)]' : ''}>
                          {onSsd
                            ? isTh
                              ? 'อยู่บน SSD (Symlink)'
                              : 'On SSD (Symlink)'
                            : isTh
                              ? 'อยู่บน HDD'
                              : 'On HDD'}
                        </span>
                      </div>
                    </div>

                    <div className="shrink-0 pl-3.5 sm:pl-0">
                      {onSsd ? (
                        <button
                          type="button"
                          onClick={() => void handleRestoreFile(asset)}
                          disabled={busyRelPath !== null}
                          className="inline-flex h-7 items-center gap-1.5 rounded-md border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-2.5 text-xs font-medium text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] disabled:opacity-50"
                        >
                          {isBusy ? (
                            <Loader2 className="h-3 w-3 animate-spin" strokeWidth={1.5} />
                          ) : (
                            <RotateCcw className="h-3 w-3" strokeWidth={1.5} />
                          )}
                          {isBusy
                            ? isTh
                              ? 'กำลังคืน...'
                              : 'Restoring...'
                            : isTh
                              ? 'คืนกลับ HDD'
                              : 'Restore to HDD'}
                        </button>
                      ) : (
                        <button
                          type="button"
                          onClick={() => void handleCopyFile(asset)}
                          disabled={busyRelPath !== null}
                          className="inline-flex h-7 items-center gap-1.5 rounded-md bg-[var(--btn-primary-bg)] px-2.5 text-xs font-medium text-[var(--btn-primary-text)] transition-colors hover:bg-[var(--btn-primary-hover)] disabled:opacity-50"
                        >
                          {isBusy ? (
                            <Loader2 className="h-3 w-3 animate-spin" strokeWidth={1.5} />
                          ) : (
                            <Zap className="h-3 w-3" strokeWidth={1.5} />
                          )}
                          {isBusy
                            ? isTh
                              ? 'กำลังคัดลอก...'
                              : 'Copying...'
                            : isTh
                              ? 'คัดลอกขึ้น SSD'
                              : 'Copy to SSD'}
                        </button>
                      )}
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </div>

        {/* Pagination Footer */}
        {filteredAssets.length > PAGE_SIZE && (
          <div className="flex items-center justify-between border-t border-[var(--border-hairline)] bg-[var(--bg-canvas)] px-5 py-2.5 text-xs">
            <span className="font-mono tabular-nums text-[var(--text-muted)]">
              Page {safePage} / {totalPages} · {filteredAssets.length}{' '}
              {isTh ? 'ไฟล์' : 'files'}
            </span>
            <div className="flex items-center gap-1.5">
              <button
                type="button"
                onClick={() => setPage(Math.max(1, safePage - 1))}
                disabled={safePage <= 1}
                className="inline-flex h-7 items-center gap-1 rounded-md border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-2 text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] disabled:pointer-events-none disabled:opacity-40"
              >
                <ChevronLeft className="h-3.5 w-3.5" strokeWidth={1.5} />
                Prev
              </button>
              <button
                type="button"
                onClick={() => setPage(Math.min(totalPages, safePage + 1))}
                disabled={safePage >= totalPages}
                className="inline-flex h-7 items-center gap-1 rounded-md border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-2 text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] disabled:pointer-events-none disabled:opacity-40"
              >
                Next
                <ChevronRight className="h-3.5 w-3.5" strokeWidth={1.5} />
              </button>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
