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

5. **UI Theme (Light / Dark / System) & Unslop Discipline**
   - Always use semantic CSS variables (`var(--bg-surface)`, `var(--text-primary)`, `var(--border-hairline)`, `var(--btn-primary-bg)`) so Light, Dark, and System themes stay consistent. Never hardcode dark-only hex colors in UI components.
