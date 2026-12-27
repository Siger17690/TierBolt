---
trigger: always_on
description: Core architectural, SSD TBW, privacy, benchmark, packaging, and UI theme guardrails for TierBolt
---

# TierBolt Project Guardrails

1. **SSD Lifespan (TBW) Protection**
   - Reading boosted game files from SSD causes virtually zero wear; repeated Boost/Evict write cycles consume TBW.
   - Keep default LRU cooldown at `48h+` (warn users if set `< 24h`) and never auto-evict immediately on game exit.

2. **Offline-First Core & Optional BYOK AI**
   - All core storage features (Scanner, Atomic Symlink Tiering, WOF Compression, SQLite WAL Crash Recovery, RAMDisk) MUST work 100% offline.
   - Gemini API (`tier-ai`) is strictly optional (BYOK), uses `store: false`, masks OS usernames (`C:\Users\***`), and falls back gracefully when offline or without a key.

3. **Real Hardware Benchmarks & Drive Detection (Windows)**
   - Disk benchmarks MUST use `FILE_FLAG_NO_BUFFERING` (with 4096-byte aligned buffers) to bypass Windows RAM Page Cache and MUST delete temporary benchmark files and empty `TierBoltBench` folders immediately after completion.
   - Never seed fake mock games when running in Tauri desktop mode (`isTauriRuntime()`).

4. **Portable & Installed Packaging**
   - Support both Portable (`portable.flag` / `TIERBOLT_PORTABLE=1` -> `<exe_dir>\data\journal.db`) and Installed (`%LOCALAPPDATA%\TierBolt\journal.db`) modes.
   - Keep Portable build outputs inside `target\portable\TierBolt-Portable` so `cargo clean` removes all build artifacts together.

5. **UI Theme (Light / Dark / System), i18n & Unslop Discipline**
   - Always use semantic CSS variables (`var(--bg-surface)`, `var(--text-primary)`, `var(--border-hairline)`, `var(--btn-primary-bg)`) so Light, Dark, and System themes stay consistent. Never hardcode dark-only hex colors in UI components.
   - Pass `language={settings.language}` to all views (`DashboardView`, `LibraryView`, `RamDiskView`, `SettingsView`) and translate all user-facing labels, banners, tooltips, and empty states so Thai mode has no stray English text.

6. **Non-Blocking Tauri Commands & Windows Console Discipline**
   - Offload file scanning, disk probes, and PowerShell/WMI calls inside Tauri commands via `tokio::task::spawn_blocking` and never hold a `Mutex` across heavy I/O so the UI never freezes.
   - Always set `creation_flags(CREATE_NO_WINDOW)` (`0x08000000`) when spawning external Windows tools (`compact.exe`, `powershell`, `imdisk`) to prevent flashing console windows.
   - Cache hardware drive probe results and only refresh them on app startup or when the user explicitly clicks **Rescan drive hardware**.

7. **Crash-Recovery & Security Guardrails**
   - Never delete original HDD files before SSD copy and integrity verification (BLAKE3 / size check) succeed, and never delete the SSD copy without a verified `.tier_bak` backup.
   - Perform Boost/Restore file swaps atomically (`MoveFileExW`) with state transitions logged in SQLite WAL (`journal.db`) beforehand so crashes recover automatically.
   - Restrict Named Pipe IPC with SDDL ACL (`SYSTEM` + `Current User` only), encrypt persisted `GEMINI_API_KEY` via Windows DPAPI (never log plaintext keys), and pass external/UI paths through `validate_safe_path`.

8. **Single-Instance, System Tray & Release Discipline**
   - Register `tauri-plugin-single-instance` first in `tauri::Builder::default()` so duplicate launches wake/focus the existing window (including from System Tray) rather than spawning duplicate watchers/tray icons; trim working set RAM when minimizing to tray.
   - Keep `autoBoostOnExit` disabled by default (opt-in per game) and never auto-modify games already on SSD or protected by strict integrity checks.
   - For releases, bump `Cargo.toml`, `tier-ui/package.json`, and `tier-ui/src-tauri/tauri.conf.json` together, and use single-quoted `--notes '...'` in Windows PowerShell 5.1 when running `gh release create`.
