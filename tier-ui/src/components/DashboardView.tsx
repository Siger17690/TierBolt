import { useEffect, useState } from 'react';
import {
  RotateCcw,
  Stethoscope,
  ExternalLink,
  Gauge,
  HardDrive,
  Loader2,
  ShieldCheck,
  Pin,
  History,
  RefreshCw,
  ChevronLeft,
  ChevronRight,
  Flame,
  Activity,
  Pause,
  Play,
} from 'lucide-react';
import type { PrewarmedGameEntry } from '../App';
import type { DiagnosticExplanation } from '@tierbolt/tier-ai';
import { StorageTreemap } from './StorageTreemap';
import {
  backend,
  formatBytes,
  formatRelativeTime,
  getAiOptions,
  isCompressedStatus,
  type ActivityLogItem,
  type AppSettings,
  type CacheValidationReport,
  type DashboardStats,
  type DriveBenchmarkResult,
  type LiveSystemMonitor,
  type ProjectItem,
  type RecoveryStatus,
  type ShaderCacheEntry,
  type StorageDriveInfo,
} from '../lib/backend';
import { t } from '../lib/i18n';

interface DashboardViewProps {
  stats: DashboardStats;
  drives: StorageDriveInfo[];
  projects: ProjectItem[];
  recovery: RecoveryStatus;
  settings: AppSettings;
  shaderCache: ShaderCacheEntry[];
  activityLog: ActivityLogItem[];
  prewarmedGames?: PrewarmedGameEntry[];
  onClearPrewarmed?: () => void;
  onAppendActivity: (entry: Omit<ActivityLogItem, 'id' | 'timestamp'>) => void;
  onClearActivity: () => void;
  onRestoreProject: (id: string) => Promise<void>;
  onRefresh: () => Promise<void>;
  onRescanDrives: () => Promise<void>;
  onOpenProjectDetails?: (projectId: string) => void;
  busyProjectId: string | null;
}

const BENCHMARK_CACHE_KEY = 'tierbolt.ui.benchmarkCache.v1';

function loadBenchmarkCache(): { hdd: DriveBenchmarkResult | null; ssd: DriveBenchmarkResult | null } {
  try {
    const raw = localStorage.getItem(BENCHMARK_CACHE_KEY);
    if (raw) {
      const parsed = JSON.parse(raw) as {
        hdd?: DriveBenchmarkResult | null;
        ssd?: DriveBenchmarkResult | null;
      };
      return { hdd: parsed.hdd ?? null, ssd: parsed.ssd ?? null };
    }
  } catch {
    // ignore corrupt cache
  }
  return { hdd: null, ssd: null };
}

export function DashboardView({
  stats,
  drives,
  projects,
  recovery,
  settings,
  shaderCache,
  activityLog,
  prewarmedGames = [],
  onClearPrewarmed,
  onAppendActivity,
  onClearActivity,
  onRestoreProject,
  onRefresh,
  onRescanDrives,
  onOpenProjectDetails,
  busyProjectId,
}: DashboardViewProps) {
  const [rescanningDrives, setRescanningDrives] = useState(false);
  const [optimizingDrive, setOptimizingDrive] = useState<string | null>(null);
  const [optimizeMsg, setOptimizeMsg] = useState<string | null>(null);
  const [initialBench] = useState(() => loadBenchmarkCache());
  const [diagnosing, setDiagnosing] = useState(false);
  const [diagnosis, setDiagnosis] = useState<DiagnosticExplanation | null>(null);
  const [benchmarking, setBenchmarking] = useState(false);
  const [hddBench, setHddBench] = useState<DriveBenchmarkResult | null>(initialBench.hdd);
  const [ssdBench, setSsdBench] = useState<DriveBenchmarkResult | null>(initialBench.ssd);
  const [benchError, setBenchError] = useState<string | null>(null);
  const [checkingIntegrity, setCheckingIntegrity] = useState(false);
  const [projectsPage, setProjectsPage] = useState(1);
  const [activityPage, setActivityPage] = useState(1);
  const [liveMonitor, setLiveMonitor] = useState<LiveSystemMonitor | null>(null);
  const [monitorPaused, setMonitorPaused] = useState(false);
  const [clearingStandby, setClearingStandby] = useState(false);
  const [standbyMsg, setStandbyMsg] = useState<{ text: string; isError: boolean } | null>(null);

  useEffect(() => {
    if (monitorPaused) return;
    let cancelled = false;
    const poll = () => {
      if (document.visibilityState !== 'visible') return;
      void backend
        .getLiveSystemMonitor()
        .then((m) => {
          if (!cancelled) setLiveMonitor(m);
        })
        .catch(() => {
          // ignore transient monitor errors
        });
    };
    poll();
    const id = window.setInterval(poll, 2000);
    return () => {
      cancelled = true;
      window.clearInterval(id);
    };
  }, [monitorPaused]);

  const PAGE_SIZE = 5;
  const projectsTotalPages = Math.max(1, Math.ceil(projects.length / PAGE_SIZE));
  const safeProjectsPage = Math.min(projectsPage, projectsTotalPages);
  const pagedProjects = projects.slice(
    (safeProjectsPage - 1) * PAGE_SIZE,
    safeProjectsPage * PAGE_SIZE
  );

  const activityTotalPages = Math.max(1, Math.ceil(activityLog.length / PAGE_SIZE));
  const safeActivityPage = Math.min(activityPage, activityTotalPages);
  const pagedActivity = activityLog.slice(
    (safeActivityPage - 1) * PAGE_SIZE,
    safeActivityPage * PAGE_SIZE
  );

  useEffect(() => {
    if (projectsPage > projectsTotalPages) {
      setProjectsPage(projectsTotalPages);
    }
  }, [projectsPage, projectsTotalPages]);

  useEffect(() => {
    if (activityPage > activityTotalPages) {
      setActivityPage(activityTotalPages);
    }
  }, [activityPage, activityTotalPages]);
  const [integrityReport, setIntegrityReport] = useState<CacheValidationReport | null>(null);

  const ssdPct =
    stats.ssd_quota_bytes > 0
      ? Math.min(100, (stats.ssd_used_bytes / stats.ssd_quota_bytes) * 100)
      : 0;

  const totalProjectBytes = projects.reduce((acc, p) => acc + p.total_size_bytes, 0);
  const totalBoostedBytes = projects.reduce((acc, p) => acc + p.tiered_size_bytes, 0);
  const totalCompressedSaved = projects.reduce(
    (acc, p) => acc + (p.compression_saved_bytes ?? 0),
    0,
  );
  const hddAfterBytes = Math.max(0, totalProjectBytes - totalBoostedBytes - totalCompressedSaved);
  const spaceFreedOnHdd = totalBoostedBytes + totalCompressedSaved;

  const primaryHddDrive =
    drives.find((d) => d.kind === 'HDD' || d.speed_tier >= 4) ??
    drives.find(
      (d) =>
        !settings.ssdCachePath.toUpperCase().startsWith(d.mount_point.slice(0, 2).toUpperCase()),
    ) ??
    drives[0];

  const handleRunBenchmark = async () => {
    setBenchmarking(true);
    setBenchError(null);
    try {
      const ssdTarget = settings.ssdCachePath || 'C:\\SmartTierCache';
      const hddTarget = primaryHddDrive
        ? `${primaryHddDrive.mount_point.replace(/\\+$/, '')}\\TierBoltBench`
        : 'D:\\TierBoltBench';

      const ssdRes = await backend.benchmarkDrive(ssdTarget);
      setSsdBench(ssdRes);

      let nextHdd: DriveBenchmarkResult | null = null;
      if (hddTarget.slice(0, 2).toUpperCase() !== ssdTarget.slice(0, 2).toUpperCase()) {
        nextHdd = await backend.benchmarkDrive(hddTarget);
      }
      setHddBench(nextHdd);
      try {
        localStorage.setItem(
          BENCHMARK_CACHE_KEY,
          JSON.stringify({ hdd: nextHdd, ssd: ssdRes }),
        );
      } catch {
        // ignore
      }
      onAppendActivity({
        action: 'benchmark',
        title: 'Quick drive benchmark (64 MB)',
        detail: `SSD ${ssdRes.read_mb_s.toFixed(0)} MB/s${nextHdd ? ` vs HDD ${nextHdd.read_mb_s.toFixed(0)} MB/s` : ''}`,
      });
    } catch (err) {
      setBenchError(err instanceof Error ? err.message : String(err));
    } finally {
      setBenchmarking(false);
    }
  };

  const handleDiagnose = async () => {
    setDiagnosing(true);
    try {
      if (stats.symlink_privilege_ok && recovery.incomplete_found === 0 && !recovery.sample_error_log) {
        const isTh = settings.language === 'th';
        setDiagnosis({
          summaryTh: isTh
            ? 'ระบบปกติสมบูรณ์ ไม่พบข้อผิดพลาดหรือรายการค้างใน WAL Journal'
            : 'System is healthy — no errors or pending WAL transactions detected',
          severity: 'low',
          possibleCauseTh: isTh
            ? 'สิทธิ์ NTFS Symlink พร้อมใช้งาน และฐานข้อมูล SQLite WAL สะอาดเรียบร้อย'
            : 'NTFS Symlink privilege is active and SQLite WAL journal is clean.',
          fixStepsTh: isTh
            ? [
                'ไม่จำเป็นต้องดำเนินการแก้ไขเพิ่มเติม',
                'สามารถใช้งาน TierBolt หรือเริ่มเล่นเกมได้ตามปกติ',
              ]
            : [
                'No action is required.',
                'You can continue using TierBolt and launching games normally.',
              ],
          source: 'offline-fallback',
        });
        return;
      }
      const category = !stats.symlink_privilege_ok ? 'SYMLINK_PRIVILEGE' : 'SQLITE_RECOVERY';
      const rawLog =
        recovery.sample_error_log ??
        (!stats.symlink_privilege_ok
          ? 'CreateSymbolicLinkW failed: ERROR_PRIVILEGE_NOT_HELD (1314) for C:\\Users\\***\\Game\\pakchunk0.pak'
          : 'SQLite WAL journal check completed: 0 incomplete transactions.');
      const { explainDiagnosticError } = await import('@tierbolt/tier-ai');
      const result = await explainDiagnosticError(
        {
          category,
          errorCode: !stats.symlink_privilege_ok ? '1314' : 'OK',
          rawLog,
          operation: !stats.symlink_privilege_ok ? 'CreateSymbolicLinkW' : 'StartupRecovery',
        },
        getAiOptions(settings),
      );
      setDiagnosis(result);
    } finally {
      setDiagnosing(false);
    }
  };

  const handleCheckIntegrity = async () => {
    setCheckingIntegrity(true);
    try {
      const report = await backend.validateCacheIntegrity();
      setIntegrityReport(report);
      onAppendActivity({
        action: 'integrity_check',
        title: 'Cache integrity check',
        detail: `${report.checked_count} checked · ${report.healthy_count} healthy · ${report.patched_count} patched · ${report.broken_count} broken`,
      });
      if (report.patched_count > 0) {
        await onRefresh();
      }
    } finally {
      setCheckingIntegrity(false);
    }
  };

  const handleToggleMockPrivilege = async () => {
    backend.setMockSymlinkPrivilege(!stats.symlink_privilege_ok);
    setDiagnosis(null);
    await onRefresh();
  };

  const countProjectsOnDrive = (mountPoint: string) => {
    const prefix = mountPoint.slice(0, 2).toUpperCase();
    return projects.filter((p) => p.root_path.toUpperCase().startsWith(prefix)).length;
  };

  const beforeReadMb = hddBench?.read_mb_s ?? 145;
  const afterReadMb = ssdBench?.read_mb_s ?? 3200;
  const speedupRatio = beforeReadMb > 0 ? afterReadMb / beforeReadMb : 1;
  const isMeasuredBench = Boolean(ssdBench || hddBench);
  const boostedProjectCount = projects.filter((p) => p.status === 'BoostedOnSsd').length;
  const compressedProjectCount = projects.filter((p) => isCompressedStatus(p.status)).length;
  const loadSampleBytes = totalBoostedBytes > 0 ? totalBoostedBytes : 5 * 1024 * 1024 * 1024;
  const loadSampleMb = loadSampleBytes / (1024 * 1024);
  const hddLoadSecs = loadSampleMb / Math.max(beforeReadMb, 1);
  const ssdLoadSecs = loadSampleMb / Math.max(afterReadMb, 1);
  const loadReductionPct = hddLoadSecs > 0 ? ((hddLoadSecs - ssdLoadSecs) / hddLoadSecs) * 100 : 0;

  return (
    <div className="space-y-6">
      <div className="flex flex-col gap-1">
        <h1 className="text-xl font-medium text-[var(--text-primary)]">
          {t(settings.language, 'dash.title')}
        </h1>
        <p className="text-sm text-[var(--text-secondary)]">
          {t(settings.language, 'dash.subtitle')}
        </p>
      </div>

      {/* Status Banner: Symlink Privilege & Crash Recovery */}
      <div className="rounded-xl border border-[var(--border-hairline)] bg-[var(--bg-surface)] p-5">
        <div className="flex flex-col gap-4 lg:flex-row lg:items-center lg:justify-between">
          <div className="flex items-start gap-3">
            <span
              className={`mt-2 h-1.5 w-1.5 shrink-0 rounded-full ${
                stats.symlink_privilege_ok ? 'bg-emerald-500' : 'bg-amber-500'
              }`}
            />
            <div>
              <div className="flex flex-wrap items-center gap-3">
                <h2 className="text-sm font-medium text-[var(--text-primary)]">
                  {stats.symlink_privilege_ok
                    ? settings.language === 'th'
                      ? 'สิทธิ์ Symlink พร้อมใช้งาน และระบบกู้คืนข้อมูลสะอาด'
                      : 'Symlink privilege ready and crash recovery clean'
                    : settings.language === 'th'
                      ? 'ต้องเปิดสิทธิ์ Symlink (ERROR_PRIVILEGE_NOT_HELD)'
                      : 'Symlink privilege required (ERROR_PRIVILEGE_NOT_HELD)'}
                </h2>
                <span className="font-mono text-xs tabular-nums text-[var(--text-muted)]">
                  {settings.language === 'th'
                    ? `WAL journal: ค้าง ${recovery.incomplete_found} รายการ`
                    : `WAL journal: ${recovery.incomplete_found} incomplete`}
                </span>
              </div>
              <p className="mt-1 text-xs text-[var(--text-secondary)]">
                {stats.symlink_privilege_ok
                  ? settings.language === 'th'
                    ? 'NTFS CreateSymbolicLinkW ทำงานปกติ ไม่มีรายการที่ค้างใน SQLite WAL'
                    : 'NTFS CreateSymbolicLinkW is active with 0 pending rollbacks in SQLite WAL'
                  : settings.language === 'th'
                    ? 'กรุณาเปิด Windows Developer Mode (ms-settings:developers) หรือรัน tier_service.exe ด้วยสิทธิ์ Local System'
                    : 'Enable Windows Developer Mode (ms-settings:developers) or run tier_service.exe as Local System'}
              </p>
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            {!stats.symlink_privilege_ok && backend.isTauri() && (
              <button
                onClick={() => void backend.openDeveloperSettings()}
                className="inline-flex h-8 items-center gap-1.5 rounded-lg bg-[var(--btn-primary-bg)] px-3 text-xs font-medium text-[var(--btn-primary-text)] transition-colors hover:bg-[var(--btn-primary-hover)]"
              >
                <ExternalLink className="h-3.5 w-3.5" strokeWidth={1.5} />
                Open Developer Mode
              </button>
            )}
            {!backend.isTauri() && (
              <button
                onClick={handleToggleMockPrivilege}
                className="h-8 rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-3 text-xs font-medium text-[var(--text-secondary)] transition-colors hover:text-[var(--text-primary)]"
              >
                {stats.symlink_privilege_ok ? 'Simulate error' : 'Restore OK'}
              </button>
            )}
            <button
              onClick={() => void handleCheckIntegrity()}
              disabled={checkingIntegrity}
              className="inline-flex h-8 items-center gap-2 rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-3 text-xs font-medium text-[var(--text-primary)] transition-colors hover:bg-[var(--bg-hover)] disabled:opacity-50"
            >
              <ShieldCheck className="h-4 w-4 text-[var(--text-secondary)]" strokeWidth={1.5} />
              {checkingIntegrity
                ? t(settings.language, 'dash.checking')
                : t(settings.language, 'dash.checkIntegrity')}
            </button>
            <button
              onClick={handleDiagnose}
              disabled={diagnosing}
              className="inline-flex h-8 items-center gap-2 rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-3 text-xs font-medium text-[var(--text-primary)] transition-colors hover:bg-[var(--bg-hover)] disabled:opacity-50"
            >
              <Stethoscope className="h-4 w-4 text-[var(--text-secondary)]" strokeWidth={1.5} />
              {diagnosing
                ? t(settings.language, 'dash.diagnosing')
                : t(settings.language, 'dash.diagnose')}
            </button>
          </div>
        </div>

        {integrityReport && (
          <div className="mt-4 rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-canvas)] p-3 text-xs text-[var(--text-secondary)]">
            <span className="font-medium text-[var(--text-primary)]">Cache integrity check:</span>{' '}
            {integrityReport.checked_count} checked · {integrityReport.healthy_count} healthy ·{' '}
            {integrityReport.patched_count} patched (stale SSD cache cleaned:{' '}
            {formatBytes(integrityReport.cleaned_bytes)}) · {integrityReport.broken_count} broken
          </div>
        )}

        {diagnosis && (
          <div className="mt-4 rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-canvas)] p-4 text-sm">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="font-medium text-[var(--text-primary)]">{diagnosis.summaryTh}</div>
              <div className="flex items-center gap-3 font-mono text-xs text-[var(--text-muted)]">
                <span>Severity: {diagnosis.severity}</span>
                <span>Source: {diagnosis.source}</span>
              </div>
            </div>
            <p className="mt-2 text-xs leading-relaxed text-[var(--text-secondary)]">
              {diagnosis.possibleCauseTh}
            </p>
            <ul className="mt-2 list-inside list-disc space-y-1 text-xs text-[var(--text-secondary)]">
              {diagnosis.fixStepsTh.map((step, idx) => (
                <li key={idx}>{step}</li>
              ))}
            </ul>
          </div>
        )}
      </div>

      {/* Storage Drives Inventory */}
      <div className="rounded-xl border border-[var(--border-hairline)] bg-[var(--bg-surface)] p-5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <h2 className="text-sm font-medium text-[var(--text-primary)]">
              {t(settings.language, 'dash.drivesTitle')}
            </h2>
            <p className="mt-0.5 text-xs text-[var(--text-secondary)]">
              {t(settings.language, 'dash.drivesSub')}
            </p>
          </div>
          <div className="flex items-center gap-2">
            <span className="font-mono text-xs tabular-nums text-[var(--text-muted)]">
              {drives.length} volume(s)
            </span>
            <button
              type="button"
              disabled={rescanningDrives}
              onClick={() => {
                setRescanningDrives(true);
                void onRescanDrives().finally(() => setRescanningDrives(false));
              }}
              className="inline-flex h-7 items-center gap-1.5 rounded-md border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-2.5 text-xs font-medium text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] disabled:opacity-50"
            >
              <RefreshCw
                className={`h-3 w-3 ${rescanningDrives ? 'animate-spin' : ''}`}
                strokeWidth={1.5}
              />
              {rescanningDrives
                ? t(settings.language, 'dash.rescanning')
                : t(settings.language, 'dash.rescanDrives')}
            </button>
          </div>
        </div>

        <div className="mt-4 grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
          {drives.map((d) => {
            const used = Math.max(0, d.total_bytes - d.available_bytes);
            const pct = d.total_bytes > 0 ? Math.min(100, (used / d.total_bytes) * 100) : 0;
            const projCount = countProjectsOnDrive(d.mount_point);
            const isCacheDrive = settings.ssdCachePath
              .toUpperCase()
              .startsWith(d.mount_point.slice(0, 2).toUpperCase());

            return (
              <div
                key={d.mount_point}
                className="rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-canvas)] p-4"
              >
                <div className="flex items-center justify-between">
                  <div className="flex items-center gap-2">
                    <HardDrive className="h-4 w-4 text-[var(--text-secondary)]" strokeWidth={1.5} />
                    <span className="font-mono text-sm font-medium text-[var(--text-primary)]">
                      {d.mount_point}
                    </span>
                    <span className="font-mono text-xs text-[var(--text-muted)]">
                      {d.hardware_label} · {d.file_system}
                    </span>
                  </div>
                  {isCacheDrive && (
                    <span className="font-mono text-xs text-[var(--accent-amber-text)]">
                      SSD cache
                    </span>
                  )}
                </div>
                {d.model && (
                  <p className="mt-1 truncate font-mono text-xs text-[var(--text-muted)]">
                    {d.model}
                  </p>
                )}

                <div className="mt-3 flex items-baseline justify-between">
                  <span className="text-base font-medium tabular-nums text-[var(--text-primary)]">
                    {formatBytes(used)}
                  </span>
                  <span className="font-mono text-xs tabular-nums text-[var(--text-muted)]">
                    of {formatBytes(d.total_bytes)}
                  </span>
                </div>

                <div className="mt-2 h-1.5 w-full overflow-hidden rounded-sm bg-[var(--bg-track)]">
                  <div
                    className={`h-full ${isCacheDrive ? 'bg-amber-500' : 'bg-zinc-500'}`}
                    style={{ width: `${pct}%` }}
                  />
                </div>

                <div className="mt-2 flex items-center justify-between font-mono text-xs tabular-nums text-[var(--text-muted)]">
                  <span>{formatBytes(d.available_bytes)} free</span>
                  <div className="flex items-center gap-2">
                    <span>{projCount} project(s)</span>
                    {!isCacheDrive && d.kind !== 'SSD' && (
                      <button
                        type="button"
                        disabled={optimizingDrive !== null}
                        title={
                          settings.language === 'th'
                            ? 'จัดเรียงไฟล์บน HDD (defrag /O) ลดการแตกกระจาย — กดเฉพาะหลังลงเกมหรืออัปแพตช์ใหญ่'
                            : 'Optimize/defragment HDD (defrag /O) — run occasionally after installing or patching large games'
                        }
                        onClick={async () => {
                          setOptimizingDrive(d.mount_point);
                          setOptimizeMsg(null);
                          try {
                            const msg = await backend.optimizeHddDrive(d.mount_point);
                            setOptimizeMsg(msg);
                            onAppendActivity({
                              action: 'benchmark',
                              title: `Optimize HDD · ${d.mount_point}`,
                              detail: msg,
                            });
                          } catch (err) {
                            setOptimizeMsg(err instanceof Error ? err.message : String(err));
                          } finally {
                            setOptimizingDrive(null);
                          }
                        }}
                        className="inline-flex h-6 items-center gap-1 rounded border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-2 font-sans text-[11px] text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] disabled:opacity-50"
                      >
                        {optimizingDrive === d.mount_point ? (
                          <Loader2 className="h-3 w-3 animate-spin" strokeWidth={1.5} />
                        ) : null}
                        {optimizingDrive === d.mount_point
                          ? settings.language === 'th'
                            ? 'กำลังจัดเรียง...'
                            : 'Optimizing...'
                          : settings.language === 'th'
                            ? 'จัดเรียง HDD'
                            : 'Optimize HDD'}
                      </button>
                    )}
                  </div>
                </div>
              </div>
            );
          })}
        </div>
        {optimizeMsg && (
          <p className="mt-3 font-mono text-xs text-[var(--text-secondary)]">{optimizeMsg}</p>
        )}
      </div>

      {/* Live RAM & Disk Monitor */}
      {(() => {
        const isTh = settings.language === 'th';
        const readMb = (liveMonitor?.disk_read_bytes_per_sec ?? 0) / (1024 * 1024);
        const writeMb = (liveMonitor?.disk_write_bytes_per_sec ?? 0) / (1024 * 1024);
        return (
          <div className="rounded-xl border border-[var(--border-hairline)] bg-[var(--bg-surface)] p-5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <Activity className="h-4 w-4 shrink-0 text-[var(--accent-amber-text)]" strokeWidth={1.5} />
                <div>
                  <h2 className="text-sm font-medium text-[var(--text-primary)]">
                    {isTh ? 'มอนิเตอร์ RAM และดิสก์ (เรียลไทม์)' : 'Live RAM & Disk Monitor'}
                  </h2>
                  <p className="mt-0.5 text-xs text-[var(--text-secondary)]">
                    {isTh
                      ? 'อัปเดตทุก 2 วินาที (หยุดอัตโนมัติเมื่อพับหน้าต่างลง System Tray)'
                      : 'Updates every 2s (auto-pauses when minimized to System Tray)'}
                  </p>
                </div>
              </div>
              <div className="flex flex-wrap items-center gap-2">
                <button
                  type="button"
                  disabled={clearingStandby}
                  onClick={async () => {
                    setClearingStandby(true);
                    setStandbyMsg(null);
                    try {
                      const res = await backend.clearStandbyRam();
                      const text = isTh
                        ? `ล้างแคช RAM เก่าเรียบร้อยแล้ว · คืนพื้นที่ได้ ${formatBytes(res.freed_bytes)}`
                        : `Cleared Standby RAM · Freed ${formatBytes(res.freed_bytes)}`;
                      setStandbyMsg({ text, isError: false });
                      onAppendActivity({
                        action: 'benchmark',
                        title: isTh ? 'ล้างแคช RAM เก่า (Clear Standby)' : 'Clear Standby RAM',
                        detail: text,
                      });
                      const next = await backend.getLiveSystemMonitor();
                      setLiveMonitor(next);
                    } catch (err) {
                      setStandbyMsg({
                        text: err instanceof Error ? err.message : String(err),
                        isError: true,
                      });
                    } finally {
                      setClearingStandby(false);
                    }
                  }}
                  className="inline-flex h-7 items-center gap-1.5 rounded-md border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-2.5 text-xs font-medium text-[var(--text-primary)] transition-colors hover:bg-[var(--bg-hover)] disabled:opacity-50"
                >
                  {clearingStandby ? (
                    <Loader2 className="h-3 w-3 animate-spin" strokeWidth={1.5} />
                  ) : (
                    <RotateCcw className="h-3 w-3" strokeWidth={1.5} />
                  )}
                  {isTh ? 'ล้างแคช RAM เก่า (Clear Standby)' : 'Clear Standby RAM'}
                </button>
                <button
                  type="button"
                  onClick={() => setMonitorPaused((p) => !p)}
                  className="inline-flex h-7 items-center gap-1.5 rounded-md border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-2.5 text-xs font-medium text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]"
                >
                  {monitorPaused ? (
                    <>
                      <Play className="h-3 w-3" strokeWidth={1.5} />
                      {isTh ? 'เล่นต่อ' : 'Resume'}
                    </>
                  ) : (
                    <>
                      <Pause className="h-3 w-3" strokeWidth={1.5} />
                      {isTh ? 'หยุดชั่วคราว' : 'Pause'}
                    </>
                  )}
                </button>
              </div>
            </div>
            {standbyMsg && (
              <p
                className={`mt-2 font-mono text-xs ${
                  standbyMsg.isError ? 'text-rose-500' : 'text-emerald-500'
                }`}
              >
                {standbyMsg.text}
              </p>
            )}

            {(() => {
              const totalBytes = liveMonitor?.total_ram_bytes ?? 0;
              const usedBytes = liveMonitor?.used_ram_bytes ?? 0;
              const availBytes = liveMonitor?.available_ram_bytes ?? 0;
              const standbyBytes = Math.min(liveMonitor?.standby_cache_bytes ?? 0, availBytes);
              const freeBytes = Math.max(0, availBytes - standbyBytes);

              const pct = (val: number) => (totalBytes > 0 ? (val / totalBytes) * 100 : 0);
              const usedP = pct(usedBytes);
              const standbyP = pct(standbyBytes);
              const freeP = Math.max(0, 100 - usedP - standbyP);

              const totalIo = readMb + writeMb;
              const readIoP = totalIo > 0 ? (readMb / totalIo) * 100 : 50;
              const writeIoP = totalIo > 0 ? 100 - readIoP : 50;

              return (
                <div className="mt-4 space-y-3">
                  {/* WizTree-style Proportional RAM Map */}
                  <div>
                    <div className="mb-1.5 flex flex-wrap items-center justify-between gap-2 text-xs">
                      <span className="font-medium text-[var(--text-primary)]">
                        {isTh
                          ? `แผนผังหน่วยความจำ RAM (ทั้งหมด ${totalBytes > 0 ? formatBytes(totalBytes) : '—'})`
                          : `RAM Map (Total ${totalBytes > 0 ? formatBytes(totalBytes) : '—'})`}
                      </span>
                      <div className="flex flex-wrap items-center gap-3 text-[11px] text-[var(--text-secondary)]">
                        <span className="inline-flex items-center gap-1.5">
                          <span className="h-2.5 w-2.5 rounded-sm bg-sky-600" />
                          {isTh ? 'RAM ใช้งาน' : 'In Use'}
                        </span>
                        <span className="inline-flex items-center gap-1.5">
                          <span className="h-2.5 w-2.5 rounded-sm bg-amber-500" />
                          {isTh ? 'Standby Cache (ไฟล์ที่อุ่นรอ)' : 'Standby Cache'}
                        </span>
                        <span className="inline-flex items-center gap-1.5">
                          <span className="h-2.5 w-2.5 rounded-sm bg-emerald-600" />
                          {isTh ? 'RAM ว่างจริง' : 'Free RAM'}
                        </span>
                      </div>
                    </div>

                    <div className="flex h-20 w-full overflow-hidden rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-canvas)]">
                      {liveMonitor ? (
                        <>
                          {usedP > 0 && (
                            <div
                              style={{ width: `${usedP}%` }}
                              title={`${isTh ? 'RAM ใช้งาน (In Use)' : 'RAM In Use'}: ${formatBytes(usedBytes)} (${usedP.toFixed(1)}%)`}
                              className="flex h-full flex-col justify-between overflow-hidden border-r border-sky-300/30 bg-sky-700/85 p-2 text-white transition-all duration-300"
                            >
                              {usedP >= 14 && (
                                <>
                                  <span className="truncate text-[11px] font-medium leading-tight">
                                    {isTh ? 'RAM ใช้งาน' : 'In Use'}
                                  </span>
                                  <span className="truncate font-mono text-xs font-medium tabular-nums text-white/95">
                                    {formatBytes(usedBytes)} · {usedP.toFixed(0)}%
                                  </span>
                                </>
                              )}
                            </div>
                          )}
                          {standbyP > 0 && (
                            <div
                              style={{ width: `${standbyP}%` }}
                              title={`${isTh ? 'Standby Cache (ตรงกับช่อง Cached ใน Task Manager)' : 'Standby Cache (matches Cached in Task Manager)'}: ${formatBytes(standbyBytes)} (${standbyP.toFixed(1)}%)`}
                              className="flex h-full flex-col justify-between overflow-hidden border-r border-amber-300/30 bg-amber-600/85 p-2 text-white transition-all duration-300"
                            >
                              {standbyP >= 12 && (
                                <>
                                  <span className="truncate text-[11px] font-medium leading-tight">
                                    {isTh ? 'Standby Cache' : 'Standby'}
                                  </span>
                                  <span className="truncate font-mono text-xs font-medium tabular-nums text-white/95">
                                    {formatBytes(standbyBytes)} · {standbyP.toFixed(0)}%
                                  </span>
                                </>
                              )}
                            </div>
                          )}
                          {freeP > 0 && (
                            <div
                              style={{ width: `${freeP}%` }}
                              title={`${isTh ? 'RAM ว่างจริง (Free RAM)' : 'Free RAM'}: ${formatBytes(freeBytes)} (${freeP.toFixed(1)}%)`}
                              className="flex h-full flex-col justify-between overflow-hidden bg-emerald-700/85 p-2 text-white transition-all duration-300"
                            >
                              {freeP >= 12 && (
                                <>
                                  <span className="truncate text-[11px] font-medium leading-tight">
                                    {isTh ? 'RAM ว่างจริง' : 'Free'}
                                  </span>
                                  <span className="truncate font-mono text-xs font-medium tabular-nums text-white/95">
                                    {formatBytes(freeBytes)} · {freeP.toFixed(0)}%
                                  </span>
                                </>
                              )}
                            </div>
                          )}
                        </>
                      ) : (
                        <div className="flex h-full w-full items-center justify-center text-xs text-[var(--text-muted)]">
                          {isTh ? 'กำลังโหลดข้อมูล RAM...' : 'Loading RAM telemetry...'}
                        </div>
                      )}
                    </div>

                    {liveMonitor && (
                      <div className="mt-2 grid grid-cols-3 gap-2 font-mono text-[11px] tabular-nums text-[var(--text-secondary)]">
                        <div className="truncate rounded border border-[var(--border-hairline)] bg-[var(--bg-canvas)] px-2.5 py-1.5">
                          <span className="text-[var(--text-muted)]">{isTh ? 'ใช้งาน: ' : 'Used: '}</span>
                          <span className="font-medium text-[var(--text-primary)]">{formatBytes(usedBytes)}</span>
                        </div>
                        <div className="truncate rounded border border-[var(--border-hairline)] bg-[var(--bg-canvas)] px-2.5 py-1.5">
                          <span className="text-[var(--text-muted)]">{isTh ? 'อุ่นรอ (Cached): ' : 'Cached: '}</span>
                          <span className="font-medium text-[var(--accent-amber-text)]">{formatBytes(standbyBytes)}</span>
                        </div>
                        <div className="truncate rounded border border-[var(--border-hairline)] bg-[var(--bg-canvas)] px-2.5 py-1.5">
                          <span className="text-[var(--text-muted)]">{isTh ? 'พร้อมใช้ (Avail): ' : 'Avail: '}</span>
                          <span className="font-medium text-emerald-500">{formatBytes(availBytes)}</span>
                        </div>
                      </div>
                    )}
                  </div>

                  {/* Proportional Disk I/O Read vs Write Bar */}
                  <div className="rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-canvas)] p-3">
                    <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                      <span className="font-medium text-[var(--text-primary)]">
                        {isTh ? 'ความเร็วดิสก์รวม (Disk I/O)' : 'Live Disk I/O'}
                      </span>
                      <span className="font-mono tabular-nums text-[var(--text-secondary)]">
                        {liveMonitor
                          ? `Read ${readMb.toFixed(1)} MB/s · Write ${writeMb.toFixed(1)} MB/s`
                          : '—'}
                      </span>
                    </div>
                    <div className="mt-2 flex h-3 w-full overflow-hidden rounded-sm bg-[var(--bg-track)]">
                      {totalIo > 0 ? (
                        <>
                          <div
                            style={{ width: `${readIoP}%` }}
                            className="h-full bg-amber-500 transition-all duration-300"
                            title={`Read: ${readMb.toFixed(1)} MB/s`}
                          />
                          <div
                            style={{ width: `${writeIoP}%` }}
                            className="h-full bg-sky-500 transition-all duration-300"
                            title={`Write: ${writeMb.toFixed(1)} MB/s`}
                          />
                        </>
                      ) : (
                        <div className="h-full w-full bg-[var(--bg-track)]" />
                      )}
                    </div>
                  </div>
                </div>
              );
            })()}
          </div>
        );
      })()}

      {/* Before vs After + Storage Impact + RAM Pre-warm */}
      <div className="grid gap-4 lg:grid-cols-2 xl:grid-cols-3">
        {/* Read Speed Before vs After */}
        <div className="rounded-xl border border-[var(--border-hairline)] bg-[var(--bg-surface)] p-5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <div className="flex items-center gap-2">
                <h2 className="text-sm font-medium text-[var(--text-primary)]">
                  {t(settings.language, 'dash.beforeAfterTitle')}
                </h2>
                <span className="rounded border border-[var(--border-hairline)] bg-[var(--bg-canvas)] px-1.5 py-0.5 font-mono text-[10px] text-[var(--text-secondary)]">
                  {isMeasuredBench
                    ? settings.language === 'th'
                      ? 'วัดจากฮาร์ดแวร์จริง'
                      : 'Measured on your hardware'
                    : settings.language === 'th'
                      ? 'ค่าประมาณ'
                      : 'Estimated'}
                </span>
              </div>
              <p className="mt-0.5 text-xs text-[var(--text-secondary)]">
                {isMeasuredBench
                  ? settings.language === 'th'
                    ? 'วัดจากการอ่านไฟล์ต่อเนื่อง 64 MB (ข้าม RAM cache)'
                    : 'Measured with 64 MB sequential drive benchmark (bypassing RAM cache)'
                  : settings.language === 'th'
                    ? 'เปรียบเทียบความเร็ว HDD กับ NVMe SSD โดยประมาณ (กดทดสอบเพื่อวัดจากฮาร์ดแวร์จริง)'
                    : 'Estimated HDD vs NVMe SSD throughput (run benchmark for real hardware data)'}
              </p>
            </div>
            <button
              onClick={() => void handleRunBenchmark()}
              disabled={benchmarking}
              className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-3 text-xs font-medium text-[var(--text-primary)] transition-colors hover:bg-[var(--bg-hover)] disabled:opacity-50"
            >
              {benchmarking ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" strokeWidth={1.5} />
              ) : (
                <Gauge className="h-3.5 w-3.5 text-[var(--text-secondary)]" strokeWidth={1.5} />
              )}
              {benchmarking
                ? t(settings.language, 'dash.benchmarking')
                : t(settings.language, 'dash.benchmarkBtn')}
            </button>
          </div>

          {benchError && (
            <p className="mt-2 font-mono text-xs text-rose-500">{benchError}</p>
          )}

          <div className="mt-4 space-y-3">
            <div>
              <div className="flex justify-between font-mono text-xs tabular-nums">
                <span className="text-[var(--text-secondary)]">
                  Before (HDD {primaryHddDrive?.mount_point ?? 'D:\\'})
                </span>
                <span className="text-[var(--text-primary)]">
                  {beforeReadMb.toFixed(0)} MB/s
                </span>
              </div>
              <div className="mt-1.5 h-2 w-full overflow-hidden rounded-sm bg-[var(--bg-track)]">
                <div
                  className="h-full bg-zinc-500"
                  style={{ width: `${Math.min(100, (beforeReadMb / Math.max(afterReadMb, 1)) * 100)}%` }}
                />
              </div>
            </div>

            <div>
              <div className="flex justify-between font-mono text-xs tabular-nums">
                <span className="text-[var(--text-secondary)]">
                  After (SSD {settings.ssdCachePath.slice(0, 2)})
                </span>
                <span className="text-[var(--accent-amber-text)]">
                  {afterReadMb.toFixed(0)} MB/s · {speedupRatio.toFixed(1)}x faster
                </span>
              </div>
              <div className="mt-1.5 h-2 w-full overflow-hidden rounded-sm bg-[var(--bg-track)]">
                <div className="h-full bg-amber-500" style={{ width: '100%' }} />
              </div>
            </div>

            <div className="rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-canvas)] p-3 text-xs">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="text-[var(--text-secondary)]">
                  {settings.language === 'th' ? 'เวลาอ่านไฟล์โดยประมาณ' : 'Estimated asset read time'} ({formatBytes(loadSampleBytes)}
                  {totalBoostedBytes > 0
                    ? settings.language === 'th'
                      ? ' บนแคช'
                      : ' cached'
                    : settings.language === 'th'
                      ? ' ตัวอย่าง'
                      : ' sample'})
                </span>
                <span className="font-mono font-medium text-[var(--accent-amber-text)]">
                  {hddLoadSecs.toFixed(1)}s → {ssdLoadSecs.toFixed(1)}s ({loadReductionPct.toFixed(0)}% faster)
                </span>
              </div>
            </div>
          </div>
        </div>

        {/* Storage Impact & SSD Quota */}
        <div className="rounded-xl border border-[var(--border-hairline)] bg-[var(--bg-surface)] p-5">
          <div className="flex items-center justify-between">
            <div>
              <h2 className="text-sm font-medium text-[var(--text-primary)]">
                {t(settings.language, 'dash.impactTitle')}
              </h2>
              <p className="mt-0.5 text-xs text-[var(--text-secondary)]">
                {t(settings.language, 'dash.impactSub')}
              </p>
            </div>
            <span className="font-mono text-xs tabular-nums text-[var(--accent-amber-text)]">
              {ssdPct.toFixed(0)}% quota
            </span>
          </div>

          <div className="mt-4 grid grid-cols-3 gap-3">
            <div className="rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-canvas)] p-3">
              <div className="text-xs text-[var(--text-muted)]">
                {settings.language === 'th' ? 'HDD ก่อนย้าย' : 'HDD before'}
              </div>
              <div className="mt-1 font-mono text-sm font-medium tabular-nums text-[var(--text-primary)]">
                {formatBytes(totalProjectBytes)}
              </div>
            </div>
            <div className="rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-canvas)] p-3">
              <div className="text-xs text-[var(--text-muted)]">
                {settings.language === 'th' ? 'HDD หลังย้าย' : 'HDD after'}
              </div>
              <div className="mt-1 font-mono text-sm font-medium tabular-nums text-[var(--text-primary)]">
                {formatBytes(hddAfterBytes)}
              </div>
            </div>
            <div className="rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-canvas)] p-3">
              <div className="text-xs text-[var(--text-muted)]">
                {settings.language === 'th' ? 'ลดลง / ประหยัดได้' : 'Offloaded / saved'}
              </div>
              <div className="mt-1 font-mono text-sm font-medium tabular-nums text-emerald-500">
                {formatBytes(spaceFreedOnHdd)}
              </div>
            </div>
          </div>

          <div className="mt-3 grid grid-cols-2 gap-3 text-xs">
            <div className="rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-canvas)] px-3 py-2">
              <span className="text-[var(--text-muted)]">
                {settings.language === 'th' ? 'คัดลอกขึ้น SSD Cache: ' : 'Copied to SSD Cache: '}
              </span>
              <span className="font-mono font-medium text-[var(--text-primary)]">
                {boostedProjectCount} {settings.language === 'th' ? 'เกม' : 'game(s)'} · {formatBytes(totalBoostedBytes)}
              </span>
            </div>
            <div className="rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-canvas)] px-3 py-2">
              <span className="text-[var(--text-muted)]">
                {settings.language === 'th' ? 'บีบอัดบน HDD: ' : 'Compressed on HDD: '}
              </span>
              <span className="font-mono font-medium text-[var(--text-primary)]">
                {compressedProjectCount} {settings.language === 'th' ? 'เกม' : 'game(s)'} · ~{formatBytes(totalCompressedSaved)}{' '}
                {settings.language === 'th' ? 'ประหยัดได้' : 'saved'}
              </span>
            </div>
          </div>

          <div className="mt-4">
            <div className="flex justify-between font-mono text-xs tabular-nums text-[var(--text-muted)]">
              <span>SSD cache: {formatBytes(stats.ssd_used_bytes)}</span>
              <span>
                Quota: {formatBytes(stats.ssd_quota_bytes)} · TBW {formatBytes(stats.tbw_bytes)}
              </span>
            </div>
            <div className="mt-1.5 h-2 w-full overflow-hidden rounded-sm bg-[var(--bg-track)]">
              <div className="h-full bg-amber-500" style={{ width: `${ssdPct}%` }} />
            </div>
            <p className="mt-2 text-xs text-[var(--text-muted)]">
              {settings.language === 'th'
                ? 'การอ่านไฟล์ไม่ทำให้เซลล์ SSD สึกหรอ — หลีกเลี่ยงการย้ายไป-กลับบ่อย ๆ บนเกมเดิมเพื่อถนอมอายุ TBW'
                : 'Reads do not wear SSD cells — avoid frequent Boost/Restore cycles on the same game to preserve TBW'}
            </p>
          </div>
        </div>

        {/* RAM Pre-warm (Standby Cache) */}
        {(() => {
          const isTh = settings.language === 'th';
          const totalPrewarmedBytes = prewarmedGames.reduce((acc, g) => acc + g.bytesWarmed, 0);
          const totalPrewarmedFiles = prewarmedGames.reduce((acc, g) => acc + g.filesWarmed, 0);
          return (
            <div className="flex flex-col rounded-xl border border-[var(--border-hairline)] bg-[var(--bg-surface)] p-5 lg:col-span-2 xl:col-span-1">
              <div className="flex items-start justify-between gap-2">
                <div className="flex items-center gap-2">
                  <Flame className="h-4 w-4 shrink-0 text-[var(--accent-amber-text)]" strokeWidth={1.5} />
                  <div>
                    <h2 className="text-sm font-medium text-[var(--text-primary)]">
                      {isTh ? 'อุ่นไฟล์เข้า RAM (Standby)' : 'RAM Pre-warm (Standby)'}
                    </h2>
                    <p className="mt-0.5 text-xs text-[var(--text-secondary)]">
                      {isTh
                        ? 'ไฟล์เกมที่อ่านรอไว้ใน RAM (0 TBW · ล้างเมื่อรีสตาร์ต)'
                        : 'Game assets cached in Windows Standby RAM (0 TBW)'}
                    </p>
                  </div>
                </div>
                {prewarmedGames.length > 0 && onClearPrewarmed && (
                  <button
                    type="button"
                    onClick={onClearPrewarmed}
                    className="h-7 shrink-0 rounded-md border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-2 text-xs text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]"
                  >
                    {isTh ? 'ล้างรายการ' : 'Clear'}
                  </button>
                )}
              </div>

              <div className="mt-4 rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-canvas)] p-3">
                <div className="text-xs text-[var(--text-muted)]">
                  {isTh ? 'ใช้ RAM อุ่นไฟล์แล้ว (รอบนี้)' : 'Pre-warmed in RAM (session)'}
                </div>
                <div className="mt-1 flex items-baseline justify-between font-mono tabular-nums">
                  <span className="text-lg font-medium text-[var(--accent-amber-text)]">
                    {formatBytes(totalPrewarmedBytes)}
                  </span>
                  <span className="text-xs text-[var(--text-muted)]">
                    {prewarmedGames.length} {isTh ? 'เกม' : 'game(s)'} · {totalPrewarmedFiles}{' '}
                    {isTh ? 'ไฟล์' : 'file(s)'}
                  </span>
                </div>
              </div>

              {prewarmedGames.length === 0 ? (
                <div className="mt-3 flex flex-1 items-center justify-center rounded-lg border border-dashed border-[var(--border-hairline)] p-4 text-center text-xs text-[var(--text-muted)]">
                  {isTh
                    ? 'ยังไม่ได้อุ่นไฟล์เกมใด กดปุ่ม อุ่นไฟล์เข้า RAM ในหน้าคลังเกมก่อนเปิดเกมได้เลย'
                    : 'No games pre-warmed yet. Click Pre-warm RAM in Library before launching a game.'}
                </div>
              ) : (
                <div className="mt-3 max-h-40 divide-y divide-[var(--border-subtle)] overflow-y-auto pr-1">
                  {prewarmedGames.map((item) => (
                    <div
                      key={item.projectId}
                      className="flex items-center justify-between gap-2 py-2 first:pt-0 last:pb-0 text-xs"
                    >
                      <div className="min-w-0">
                        {onOpenProjectDetails ? (
                          <button
                            type="button"
                            onClick={() => onOpenProjectDetails(item.projectId)}
                            className="truncate text-left font-medium text-[var(--text-primary)] hover:underline"
                          >
                            {item.projectName}
                          </button>
                        ) : (
                          <div className="truncate font-medium text-[var(--text-primary)]">
                            {item.projectName}
                          </div>
                        )}
                        <div className="font-mono text-[11px] text-[var(--text-muted)]">
                          {item.filesWarmed} {isTh ? 'ไฟล์' : 'files'} ·{' '}
                          {formatRelativeTime(item.warmedAt)}
                        </div>
                      </div>
                      <span className="shrink-0 font-mono font-medium tabular-nums text-[var(--accent-amber-text)]">
                        {formatBytes(item.bytesWarmed)}
                      </span>
                    </div>
                  ))}
                </div>
              )}
            </div>
          );
        })()}
      </div>

      {/* Game & Project Locations + Recent Activity Side-by-Side */}
      <div className="grid items-start gap-4 xl:grid-cols-2">
      {/* Game & Project Locations Summary */}
      <div className="rounded-xl border border-[var(--border-hairline)] bg-[var(--bg-surface)] p-5">
        <div className="flex items-center justify-between">
          <div>
            <h2 className="text-sm font-medium text-[var(--text-primary)]">
              {t(settings.language, 'dash.locationsTitle')}
            </h2>
            <p className="mt-0.5 text-xs text-[var(--text-secondary)]">
              {t(settings.language, 'dash.locationsSub')}
            </p>
          </div>
          <span className="font-mono text-xs tabular-nums text-[var(--text-muted)]">
            {projects.length} total
          </span>
        </div>

        {projects.length === 0 ? (
          <div className="mt-4 rounded-lg border border-dashed border-[var(--border-hairline)] p-6 text-center text-xs text-[var(--text-muted)]">
            No games or projects added yet. Open Library and click Auto-detect games or Add folder
          </div>
        ) : (
          <>
            <div className="mt-4 divide-y divide-[var(--border-subtle)]">
              {pagedProjects.map((proj) => {
              const isBoosted = proj.status === 'BoostedOnSsd';
              const isCompressed = isCompressedStatus(proj.status);
              const driveLetter = proj.root_path.slice(0, 2).toUpperCase();

              return (
                <div
                  key={proj.id}
                  className="flex flex-col gap-3 py-3.5 first:pt-0 last:pb-0 sm:flex-row sm:items-center sm:justify-between"
                >
                  <div className="min-w-0">
                    <div className="flex flex-wrap items-center gap-2.5">
                      <span
                        className={`h-1.5 w-1.5 shrink-0 rounded-full ${
                          isBoosted
                            ? 'bg-amber-500'
                            : isCompressed
                              ? 'bg-emerald-500'
                              : 'bg-[var(--text-muted)]'
                        }`}
                      />
                      {onOpenProjectDetails ? (
                        <button
                          type="button"
                          onClick={() => onOpenProjectDetails(proj.id)}
                          title={
                            settings.language === 'th'
                              ? 'เปิดหน้ารายละเอียดไฟล์ในคลังเกม'
                              : 'Open file details in Project Library'
                          }
                          className="group inline-flex min-w-0 items-center gap-1 truncate text-left text-sm font-medium text-[var(--text-primary)] hover:underline"
                        >
                          <span className="truncate">{proj.name}</span>
                          <ChevronRight
                            className="h-3.5 w-3.5 shrink-0 text-[var(--text-muted)] transition-transform group-hover:translate-x-0.5 group-hover:text-[var(--text-primary)]"
                            strokeWidth={1.5}
                          />
                        </button>
                      ) : (
                        <span className="truncate text-sm font-medium text-[var(--text-primary)]">
                          {proj.name}
                        </span>
                      )}
                      {proj.pinned && (
                        <span className="inline-flex items-center gap-1 rounded border border-amber-500/40 bg-amber-500/10 px-1.5 py-0.5 font-mono text-[10px] text-[var(--accent-amber-text)]">
                          <Pin className="h-2.5 w-2.5" strokeWidth={1.5} />
                          Pinned
                        </span>
                      )}
                      {proj.is_playing && (
                        <span className="rounded border border-emerald-500/40 bg-emerald-500/10 px-1.5 py-0.5 font-mono text-[10px] text-emerald-500">
                          Playing
                        </span>
                      )}
                      <span className="rounded border border-[var(--border-hairline)] bg-[var(--bg-canvas)] px-1.5 py-0.5 font-mono text-xs text-[var(--text-secondary)]">
                        {driveLetter}
                      </span>
                      {proj.detected_engine && (
                        <span className="font-mono text-xs text-[var(--text-muted)]">
                          {proj.detected_engine}
                        </span>
                      )}
                    </div>
                    <p className="mt-1 truncate pl-4 font-mono text-xs text-[var(--text-muted)]">
                      {proj.root_path}
                    </p>
                  </div>

                  <div className="flex items-center gap-4">
                    <div className="text-right font-mono text-xs tabular-nums">
                      <div className="text-[var(--text-primary)]">
                        {isBoosted
                          ? `${formatBytes(proj.tiered_size_bytes)} on SSD${
                              proj.boost_coverage_pct !== undefined && proj.boost_coverage_pct < 99.5
                                ? ` (${proj.boost_coverage_pct.toFixed(0)}%)`
                                : ''
                            }`
                          : isCompressed
                            ? `Saved ${formatBytes(proj.compression_saved_bytes ?? 0)}`
                            : `${formatBytes(proj.total_size_bytes)} on HDD`}
                      </div>
                      <div className="text-[var(--text-muted)]">
                        Last played: {formatRelativeTime(proj.last_played_at ?? proj.last_accessed)}
                      </div>
                    </div>
                    {isBoosted && (
                      <button
                        onClick={() => onRestoreProject(proj.id)}
                        disabled={busyProjectId === proj.id}
                        className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-3 text-xs font-medium text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] disabled:opacity-50"
                      >
                        <RotateCcw className="h-3.5 w-3.5" strokeWidth={1.5} />
                        {busyProjectId === proj.id ? 'Restoring...' : 'Restore'}
                      </button>
                    )}
                  </div>
                </div>
              );
            })}
            </div>
            {projectsTotalPages > 1 && (
              <PaginationControls
                page={safeProjectsPage}
                totalPages={projectsTotalPages}
                totalItems={projects.length}
                onPageChange={setProjectsPage}
              />
            )}
          </>
        )}
      </div>

      {/* Recent Activity Log */}
      <div className="rounded-xl border border-[var(--border-hairline)] bg-[var(--bg-surface)] p-5">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2">
            <History className="h-4 w-4 text-[var(--text-secondary)]" strokeWidth={1.5} />
            <div>
              <h2 className="text-sm font-medium text-[var(--text-primary)]">
                {t(settings.language, 'dash.activityTitle')}
              </h2>
              <p className="mt-0.5 text-xs text-[var(--text-secondary)]">
                {t(settings.language, 'dash.activitySub')}
              </p>
            </div>
          </div>
          {activityLog.length > 0 && (
            <button
              onClick={onClearActivity}
              className="h-7 rounded-md border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-2.5 text-xs text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]"
            >
              {t(settings.language, 'dash.clearLog')}
            </button>
          )}
        </div>

        {activityLog.length === 0 ? (
          <div className="mt-4 rounded-lg border border-dashed border-[var(--border-hairline)] p-5 text-center text-xs text-[var(--text-muted)]">
            {settings.language === 'th'
              ? 'ยังไม่มีบันทึกการทำงาน ลองคัดลอกขึ้น SSD Cache, บีบอัด หรือทดสอบความเร็วไดรฟ์เพื่อดูประวัติที่นี่'
              : 'No actions recorded yet. Run Copy to SSD Cache, Compress, or Quick drive benchmark to see activity here.'}
          </div>
        ) : (
          <>
            <div className="mt-4 divide-y divide-[var(--border-subtle)]">
              {pagedActivity.map((item) => (
                <div key={item.id} className="flex flex-wrap items-center justify-between gap-2 py-2.5 first:pt-0 last:pb-0 text-xs">
                  <div className="min-w-0">
                    <div className="font-medium text-[var(--text-primary)]">{item.title}</div>
                    <div className="font-mono text-[var(--text-muted)]">{item.detail}</div>
                  </div>
                  <span className="font-mono tabular-nums text-[var(--text-muted)]">
                    {formatRelativeTime(item.timestamp)}
                  </span>
                </div>
              ))}
            </div>
            {activityTotalPages > 1 && (
              <PaginationControls
                page={safeActivityPage}
                totalPages={activityTotalPages}
                totalItems={activityLog.length}
                onPageChange={setActivityPage}
              />
            )}
          </>
        )}
      </div>
      </div>

      {/* Game Storage Map (WizTree style) */}
      <StorageTreemap
        projects={projects}
        language={settings.language}
        onSelectProject={onOpenProjectDetails}
      />

      {/* Shader Cache Health Check */}
      {shaderCache.length > 0 && (
        <div className="rounded-xl border border-[var(--border-hairline)] bg-[var(--bg-surface)] p-5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h2 className="text-sm font-medium text-[var(--text-primary)]">
                {t(settings.language, 'dash.shaderTitle')}
              </h2>
              <p className="mt-0.5 text-xs text-[var(--text-secondary)]">
                {t(settings.language, 'dash.shaderSub')}
              </p>
            </div>
          </div>
          <div className="mt-4 grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
            {shaderCache.map((sc) => (
              <div
                key={sc.name}
                className="rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-canvas)] p-3 text-xs"
              >
                <div className="flex items-center justify-between gap-2">
                  <span className="font-medium text-[var(--text-primary)]">{sc.name}</span>
                  <span
                    className={`font-mono text-[10px] ${
                      sc.exists && sc.on_ssd ? 'text-emerald-500' : 'text-[var(--text-muted)]'
                    }`}
                  >
                    {sc.exists ? (sc.on_ssd ? `${sc.drive_letter} SSD` : `${sc.drive_letter} HDD`) : 'Not found'}
                  </span>
                </div>
                <div className="mt-1.5 font-mono text-sm font-medium tabular-nums text-[var(--text-primary)]">
                  {sc.exists ? formatBytes(sc.size_bytes) : '—'}
                </div>
              </div>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}

function PaginationControls({
  page,
  totalPages,
  totalItems,
  onPageChange,
}: {
  page: number;
  totalPages: number;
  totalItems: number;
  onPageChange: (nextPage: number) => void;
}) {
  return (
    <div className="mt-4 flex items-center justify-between border-t border-[var(--border-subtle)] pt-3 text-xs">
      <span className="font-mono tabular-nums text-[var(--text-muted)]">
        Page {page} / {totalPages} · {totalItems} items
      </span>
      <div className="flex items-center gap-1.5">
        <button
          type="button"
          onClick={() => onPageChange(Math.max(1, page - 1))}
          disabled={page <= 1}
          aria-label="Previous page"
          className="inline-flex h-7 items-center gap-1 rounded-md border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-2 text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] disabled:pointer-events-none disabled:opacity-40"
        >
          <ChevronLeft className="h-3.5 w-3.5" strokeWidth={1.5} />
          Prev
        </button>
        <button
          type="button"
          onClick={() => onPageChange(Math.min(totalPages, page + 1))}
          disabled={page >= totalPages}
          aria-label="Next page"
          className="inline-flex h-7 items-center gap-1 rounded-md border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-2 text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] disabled:pointer-events-none disabled:opacity-40"
        >
          Next
          <ChevronRight className="h-3.5 w-3.5" strokeWidth={1.5} />
        </button>
      </div>
    </div>
  );
}
