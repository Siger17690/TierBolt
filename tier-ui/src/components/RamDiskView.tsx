import { useState } from 'react';
import { RefreshCw, Power, PowerOff, ShieldCheck, AlertOctagon, FolderCheck } from 'lucide-react';
import { formatRelativeTime, type RamDiskStatus } from '../lib/backend';
import { t, type Language } from '../lib/i18n';

interface RamDiskViewProps {
  status: RamDiskStatus;
  language?: Language;
  onMount: (mountPoint: string, sizeMb: number, targetShaderDir: string, backupDir: string) => Promise<void>;
  onSync: (mountPoint: string, backupDir: string) => Promise<void>;
  onUnmount: (mountPoint: string, backupDir: string) => Promise<void>;
}

const SHADER_CACHE_ALLOWLIST = [
  {
    label: 'NVIDIA DXCache',
    path: '%LOCALAPPDATA%\\NVIDIA\\DXCache',
    desc: 'DirectX shader pipeline cache for NVIDIA GPUs',
  },
  {
    label: 'AMD DxCache',
    path: '%LOCALAPPDATA%\\AMD\\DxCache',
    desc: 'DirectX / RADV shader cache for Radeon GPUs',
  },
  {
    label: 'Unreal ShaderDebugInfo',
    path: 'Saved\\ShaderDebugInfo',
    desc: 'Unreal Engine 5 compiled shader cache',
  },
  {
    label: 'DirectX Shader Cache',
    path: '%LOCALAPPDATA%\\D3DSCache',
    desc: 'Windows OS-level D3D12 shader cache',
  },
];

export function RamDiskView({ status, language = 'th', onMount, onSync, onUnmount }: RamDiskViewProps) {
  const isTh = language === 'th';
  const [mountPoint, setMountPoint] = useState(status.mount_point ?? 'R:\\ShaderCache');
  const [selectedShaderDir, setSelectedShaderDir] = useState(SHADER_CACHE_ALLOWLIST[0].path);
  const [backupDir, setBackupDir] = useState('C:\\SmartTierCache\\ShaderBackup');
  const [sizeMb, setSizeMb] = useState(() => Math.min(2048, status.max_allowed_mb || 4096));
  const [busy, setBusy] = useState(false);

  const totalRamGb = (status.system_ram_mb / 1024).toFixed(0);
  const maxAllowedGb = (status.max_allowed_mb / 1024).toFixed(1);
  const sizePctOfSystem = status.system_ram_mb > 0 ? (sizeMb / status.system_ram_mb) * 100 : 0;
  const allocatedPctOfCap = Math.min(100, (sizeMb / Math.max(1, status.max_allowed_mb)) * 100);

  const handleMount = async () => {
    setBusy(true);
    try {
      await onMount(mountPoint, sizeMb, selectedShaderDir, backupDir);
    } finally {
      setBusy(false);
    }
  };

  const handleSync = async () => {
    setBusy(true);
    try {
      await onSync(status.mount_point ?? mountPoint, backupDir);
    } finally {
      setBusy(false);
    }
  };

  const handleUnmount = async () => {
    setBusy(true);
    try {
      await onUnmount(status.mount_point ?? mountPoint, backupDir);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="space-y-6">
      <div>
        <h1 className="text-xl font-medium text-[var(--text-primary)]">{t(language, 'ram.title')}</h1>
        <p className="mt-1 text-sm text-[var(--text-secondary)]">
          {t(language, 'ram.subtitle')}
        </p>
      </div>

      {/* System RAM Safety Gauge & Live Mount Status */}
      <div className="grid gap-4 md:grid-cols-2">
        <div className="rounded-xl border border-[var(--border-hairline)] bg-[var(--bg-surface)] p-5">
          <div className="flex items-center justify-between">
            <span className="text-xs font-medium text-[var(--text-secondary)]">
              {isTh ? 'ขีดจำกัดความปลอดภัยของ RAM' : 'System RAM safety guardrail'}
            </span>
            <span className="inline-flex items-center gap-1.5 font-mono text-xs text-[var(--text-secondary)]">
              <span
                className={`h-1.5 w-1.5 rounded-full ${
                  status.eligible ? 'bg-emerald-500' : 'bg-rose-500'
                }`}
              />
              {status.eligible
                ? isTh
                  ? 'พร้อมใช้งาน (>= 16 GB)'
                  : 'Eligible (>= 16 GB)'
                : isTh
                  ? 'ถูกจำกัด (< 16 GB)'
                  : 'Blocked (< 16 GB)'}
            </span>
          </div>

          <div className="mt-3 flex items-baseline justify-between">
            <span className="text-2xl font-medium tabular-nums text-[var(--text-primary)]">
              {totalRamGb} GB RAM
            </span>
            <span className="font-mono text-xs tabular-nums text-[var(--text-muted)]">
              Cap: {maxAllowedGb} GB (15%)
            </span>
          </div>

          {/* Calibrated Gauge Bar */}
          <div className="mt-4">
            <div className="flex justify-between font-mono text-xs tabular-nums text-[var(--text-muted)]">
              <span>
                Allocated {(sizeMb / 1024).toFixed(2)} GB ({sizePctOfSystem.toFixed(1)}%)
              </span>
              <span className="text-[var(--accent-amber-text)]">{allocatedPctOfCap.toFixed(0)}% of cap</span>
            </div>
            <div className="relative mt-2 h-2.5 w-full overflow-hidden rounded-sm bg-[var(--bg-track)]">
              <div
                className="h-full bg-amber-500"
                style={{ width: `${allocatedPctOfCap}%` }}
              />
              <div
                className="absolute inset-y-0 right-0 w-0.5 bg-[var(--text-muted)]"
                title="15% hard cap"
              />
            </div>
          </div>

          <div className="mt-4 flex items-center gap-2 text-xs text-[var(--text-muted)]">
            <ShieldCheck className="h-4 w-4 shrink-0 text-emerald-500" strokeWidth={1.5} />
            <span>
              {isTh
                ? 'ต้องมี RAM อย่างน้อย 16 GB และจำกัดไม่เกิน 15% ของ RAM จริง'
                : 'Minimum 16 GB RAM required and strictly capped at 15% physical RAM'}
            </span>
          </div>
        </div>

        {/* Live Mount Status */}
        <div className="rounded-xl border border-[var(--border-hairline)] bg-[var(--bg-surface)] p-5">
          <div className="flex items-center justify-between">
            <span className="text-xs font-medium text-[var(--text-secondary)]">
              {isTh ? 'สถานะไดรฟ์ RAMDisk' : 'Volume status'}
            </span>
            <span className="inline-flex items-center gap-1.5 font-mono text-xs text-[var(--text-primary)]">
              <span
                className={`h-1.5 w-1.5 rounded-full ${
                  status.mounted ? 'bg-emerald-500' : 'bg-[var(--text-muted)]'
                }`}
              />
              {status.mounted
                ? isTh
                  ? 'เชื่อมต่อแล้ว'
                  : 'Mounted'
                : isTh
                  ? 'ไม่ได้เชื่อมต่อ'
                  : 'Unmounted'}
            </span>
          </div>

          <div className="mt-4 space-y-2.5 text-xs">
            <div className="flex items-center justify-between">
              <span className="text-[var(--text-muted)]">{isTh ? 'จุดเชื่อมต่อ (Mount point)' : 'Mount point'}</span>
              <span className="font-mono text-[var(--text-primary)]">{status.mount_point ?? '—'}</span>
            </div>
            <div className="flex items-center justify-between">
              <span className="text-[var(--text-muted)]">{isTh ? 'การใช้งานพื้นที่' : 'Volume usage'}</span>
              <span className="font-mono tabular-nums text-[var(--text-primary)]">
                {status.mounted ? `${status.used_mb} MB / ${status.size_mb} MB` : '0 MB'}
              </span>
            </div>
            <div className="flex items-center justify-between">
              <span className="text-[var(--text-muted)]">{isTh ? 'ซิงก์สำรองข้อมูลล่าสุด' : 'Last persistence sync'}</span>
              <span className="font-mono tabular-nums text-[var(--text-secondary)]">
                {formatRelativeTime(status.last_synced_at)}
              </span>
            </div>
          </div>

          <div className="mt-5 flex flex-wrap gap-2">
            {!status.mounted ? (
              <button
                onClick={handleMount}
                disabled={busy || !status.eligible}
                className="inline-flex h-8 items-center gap-1.5 rounded-lg bg-[var(--btn-primary-bg)] px-3.5 text-xs font-medium text-[var(--btn-primary-text)] transition-colors hover:bg-[var(--btn-primary-hover)] disabled:opacity-40"
              >
                <Power className="h-3.5 w-3.5" strokeWidth={1.5} />
                {isTh ? 'เปิดใช้งาน RAMDisk' : 'Mount RAMDisk'}
              </button>
            ) : (
              <>
                <button
                  onClick={handleSync}
                  disabled={busy}
                  className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-raised)] px-3 text-xs font-medium text-[var(--text-secondary)] transition-colors hover:bg-[var(--bg-hover)] disabled:opacity-50"
                >
                  <RefreshCw
                    className={`h-3.5 w-3.5 ${busy ? 'animate-spin' : ''}`}
                    strokeWidth={1.5}
                  />
                  {isTh ? 'ซิงก์ลง SSD' : 'Sync to SSD'}
                </button>
                <button
                  onClick={handleUnmount}
                  disabled={busy}
                  className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-rose-500/30 bg-rose-500/10 px-3 text-xs font-medium text-rose-500 transition-colors hover:bg-rose-500/20 disabled:opacity-50"
                >
                  <PowerOff className="h-3.5 w-3.5" strokeWidth={1.5} />
                  {isTh ? 'ซิงก์และปิด RAMDisk' : 'Sync & unmount'}
                </button>
              </>
            )}
          </div>
        </div>
      </div>

      {/* Configuration & Allowlist */}
      <div className="space-y-5 rounded-xl border border-[var(--border-hairline)] bg-[var(--bg-surface)] p-5">
        <div className="grid gap-4 md:grid-cols-3">
          <div>
            <label className="block text-xs font-medium text-[var(--text-secondary)]">Mount point</label>
            <input
              type="text"
              value={mountPoint}
              onChange={(e) => setMountPoint(e.target.value)}
              disabled={status.mounted}
              className="mt-1.5 h-9 w-full rounded-lg border border-[var(--border-input)] bg-[var(--bg-input)] px-3 font-mono text-sm text-[var(--text-primary)] disabled:opacity-50 focus:outline-none"
            />
          </div>
          <div>
            <label className="block text-xs font-medium text-[var(--text-secondary)]">Persistent backup folder</label>
            <input
              type="text"
              value={backupDir}
              onChange={(e) => setBackupDir(e.target.value)}
              className="mt-1.5 h-9 w-full rounded-lg border border-[var(--border-input)] bg-[var(--bg-input)] px-3 font-mono text-sm text-[var(--text-primary)] focus:outline-none"
            />
          </div>
          <div>
            <label className="block font-mono text-xs font-medium tabular-nums text-[var(--text-secondary)]">
              RAMDisk size: {sizeMb} MB (Max {status.max_allowed_mb} MB)
            </label>
            <input
              type="range"
              min={512}
              max={Math.max(512, status.max_allowed_mb)}
              step={256}
              value={sizeMb}
              disabled={status.mounted}
              onChange={(e) => setSizeMb(Number(e.target.value))}
              className="mt-3.5 w-full accent-amber-500"
            />
          </div>
        </div>

        <div>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h2 className="text-sm font-medium text-[var(--text-primary)]">Shader cache allowlist</h2>
            <span className="inline-flex items-center gap-1.5 text-xs text-[var(--accent-amber-text)]">
              <AlertOctagon className="h-3.5 w-3.5" strokeWidth={1.5} />
              Save game directories are blocked
            </span>
          </div>

          <div className="mt-3 grid gap-2.5 sm:grid-cols-2">
            {SHADER_CACHE_ALLOWLIST.map((item) => {
              const active = selectedShaderDir === item.path;
              return (
                <button
                  key={item.path}
                  type="button"
                  onClick={() => setSelectedShaderDir(item.path)}
                  className={`flex items-start gap-3 rounded-lg border p-3 text-left transition-colors ${
                    active
                      ? 'border-amber-500/40 bg-[var(--bg-hover)]'
                      : 'border-[var(--border-hairline)] bg-[var(--bg-canvas)] hover:border-[var(--border-input)]'
                  }`}
                >
                  <FolderCheck
                    className={`mt-0.5 h-4 w-4 shrink-0 ${
                      active ? 'text-[var(--accent-amber-text)]' : 'text-[var(--text-muted)]'
                    }`}
                    strokeWidth={1.5}
                  />
                  <div className="min-w-0">
                    <div className="text-sm font-medium text-[var(--text-primary)]">{item.label}</div>
                    <div className="truncate font-mono text-xs text-[var(--text-secondary)]">{item.path}</div>
                    <div className="mt-0.5 text-xs text-[var(--text-muted)]">{item.desc}</div>
                  </div>
                </button>
              );
            })}
          </div>
        </div>
      </div>
    </div>
  );
}
