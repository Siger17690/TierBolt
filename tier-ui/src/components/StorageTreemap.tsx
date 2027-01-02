import { useMemo, useState } from 'react';
import { formatBytes, isCompressedStatus, type ProjectItem } from '../lib/backend';
import type { Language } from '../lib/i18n';

interface StorageTreemapProps {
  projects: ProjectItem[];
  language: Language;
  onSelectProject?: (projectId: string) => void;
}

interface TreemapRect {
  project: ProjectItem;
  x: number;
  y: number;
  w: number;
  h: number;
  pct: number;
  colorClass: string;
}

const HDD_PALETTE = [
  'bg-sky-700/80 hover:bg-sky-600/90 border-sky-400/30',
  'bg-indigo-700/80 hover:bg-indigo-600/90 border-indigo-400/30',
  'bg-teal-700/80 hover:bg-teal-600/90 border-teal-400/30',
  'bg-slate-600/85 hover:bg-slate-500/90 border-slate-400/30',
  'bg-violet-700/80 hover:bg-violet-600/90 border-violet-400/30',
  'bg-cyan-700/80 hover:bg-cyan-600/90 border-cyan-400/30',
];

function tileColorClass(proj: ProjectItem, index: number): string {
  if (proj.status === 'BoostedOnSsd') {
    return 'bg-amber-600/85 hover:bg-amber-500/95 border-amber-300/40';
  }
  if (isCompressedStatus(proj.status)) {
    return 'bg-emerald-700/85 hover:bg-emerald-600/95 border-emerald-300/40';
  }
  return HDD_PALETTE[index % HDD_PALETTE.length];
}

function layoutBinary(
  items: { project: ProjectItem; value: number; index: number }[],
  x: number,
  y: number,
  w: number,
  h: number,
  total: number,
  out: TreemapRect[],
) {
  if (items.length === 0 || w <= 0 || h <= 0) return;
  if (items.length === 1) {
    const it = items[0];
    out.push({
      project: it.project,
      x,
      y,
      w,
      h,
      pct: total > 0 ? (it.value / total) * 100 : 0,
      colorClass: tileColorClass(it.project, it.index),
    });
    return;
  }

  const sum = items.reduce((acc, it) => acc + it.value, 0);
  if (sum <= 0) return;

  let acc = 0;
  let split = 1;
  let bestDiff = Infinity;
  for (let i = 0; i < items.length - 1; i++) {
    acc += items[i].value;
    const diff = Math.abs(acc - sum / 2);
    if (diff < bestDiff) {
      bestDiff = diff;
      split = i + 1;
    }
  }

  const left = items.slice(0, split);
  const right = items.slice(split);
  const leftSum = left.reduce((a, b) => a + b.value, 0);
  const ratio = Math.max(0.05, Math.min(0.95, leftSum / sum));

  if (w >= h) {
    const lw = w * ratio;
    layoutBinary(left, x, y, lw, h, total, out);
    layoutBinary(right, x + lw, y, w - lw, h, total, out);
  } else {
    const lh = h * ratio;
    layoutBinary(left, x, y, w, lh, total, out);
    layoutBinary(right, x, y + lh, w, h - lh, total, out);
  }
}

export function StorageTreemap({ projects, language, onSelectProject }: StorageTreemapProps) {
  const isTh = language === 'th';
  const [hovered, setHovered] = useState<TreemapRect | null>(null);

  const { rects, totalBytes } = useMemo(() => {
    const valid = projects
      .filter((p) => p.total_size_bytes > 0)
      .sort((a, b) => b.total_size_bytes - a.total_size_bytes);
    const total = valid.reduce((acc, p) => acc + p.total_size_bytes, 0);
    const out: TreemapRect[] = [];
    layoutBinary(
      valid.map((project, index) => ({ project, value: project.total_size_bytes, index })),
      0,
      0,
      100,
      100,
      total,
      out,
    );
    return { rects: out, totalBytes: total };
  }, [projects]);

  const statusLabel = (proj: ProjectItem): string => {
    if (proj.status === 'BoostedOnSsd') {
      return isTh ? 'บน SSD Cache' : 'Boosted on SSD';
    }
    if (isCompressedStatus(proj.status)) {
      return isTh ? 'บีบอัด (XPRESS8K)' : 'Compressed (XPRESS8K)';
    }
    return isTh ? 'บน HDD' : 'On HDD';
  };

  return (
    <div className="rounded-xl border border-[var(--border-hairline)] bg-[var(--bg-surface)] p-5">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 className="text-sm font-medium text-[var(--text-primary)]">
            {isTh ? 'แผนผังพื้นที่เกม (สไตล์ WizTree)' : 'Game storage map (WizTree style)'}
          </h2>
          <p className="mt-0.5 text-xs text-[var(--text-secondary)]">
            {isTh
              ? `สัดส่วนขนาดเกมทั้งหมด ${formatBytes(totalBytes)} · คลิกที่กล่องเพื่อเปิดดูรายละเอียดไฟล์`
              : `Proportional size of all ${formatBytes(totalBytes)} · click any tile to inspect files`}
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-3 text-[11px] text-[var(--text-secondary)]">
          <span className="inline-flex items-center gap-1.5">
            <span className="h-2.5 w-2.5 rounded-sm bg-amber-500" />
            {isTh ? 'SSD Cache' : 'SSD Cache'}
          </span>
          <span className="inline-flex items-center gap-1.5">
            <span className="h-2.5 w-2.5 rounded-sm bg-emerald-600" />
            {isTh ? 'บีบอัด' : 'Compressed'}
          </span>
          <span className="inline-flex items-center gap-1.5">
            <span className="h-2.5 w-2.5 rounded-sm bg-sky-600" />
            {isTh ? 'HDD' : 'HDD'}
          </span>
        </div>
      </div>

      {rects.length === 0 ? (
        <div className="mt-4 flex h-32 items-center justify-center rounded-lg border border-dashed border-[var(--border-hairline)] text-xs text-[var(--text-muted)]">
          {isTh
            ? 'ยังไม่มีข้อมูลขนาดเกม เพิ่มเกมในหน้าคลังเกมเพื่อแสดงแผนผังพื้นที่'
            : 'No games yet. Add games in Library to visualize storage usage.'}
        </div>
      ) : (
        <>
          <div className="relative mt-4 h-56 w-full overflow-hidden rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-canvas)]">
            {rects.map((rect) => {
              const showTitle = rect.w >= 12 && rect.h >= 18;
              const showMeta = rect.w >= 15 && rect.h >= 30;
              return (
                <button
                  key={rect.project.id}
                  type="button"
                  onMouseEnter={() => setHovered(rect)}
                  onMouseLeave={() => setHovered(null)}
                  onClick={() => onSelectProject?.(rect.project.id)}
                  title={`${rect.project.name} — ${formatBytes(rect.project.total_size_bytes)} (${rect.pct.toFixed(1)}%) · ${statusLabel(rect.project)}`}
                  style={{
                    left: `${rect.x}%`,
                    top: `${rect.y}%`,
                    width: `${rect.w}%`,
                    height: `${rect.h}%`,
                  }}
                  className={`absolute flex flex-col items-start justify-start overflow-hidden border p-1.5 text-left text-white transition-colors focus:outline-none focus:ring-2 focus:ring-[var(--text-primary)] ${rect.colorClass}`}
                >
                  {showTitle && (
                    <span className="w-full truncate text-[11px] font-medium leading-tight drop-shadow-sm">
                      {rect.project.name}
                    </span>
                  )}
                  {showMeta && (
                    <span className="mt-0.5 truncate font-mono text-[10px] text-white/90 drop-shadow-sm">
                      {formatBytes(rect.project.total_size_bytes)} · {rect.pct.toFixed(1)}%
                    </span>
                  )}
                </button>
              );
            })}
          </div>

          <div className="mt-2.5 flex min-h-[20px] flex-wrap items-center justify-between gap-2 font-mono text-[11px] text-[var(--text-secondary)]">
            {hovered ? (
              <>
                <span className="truncate font-sans font-medium text-[var(--text-primary)]">
                  {hovered.project.name}
                </span>
                <span>
                  {formatBytes(hovered.project.total_size_bytes)} ({hovered.pct.toFixed(1)}%) ·{' '}
                  {statusLabel(hovered.project)}
                </span>
              </>
            ) : (
              <span className="font-sans text-[var(--text-muted)]">
                {isTh
                  ? 'เลื่อนเมาส์ชี้บนกล่องเพื่อดูรายละเอียดขนาดและสถานะ'
                  : 'Hover over any block to inspect size and storage status'}
              </span>
            )}
          </div>
        </>
      )}
    </div>
  );
}
