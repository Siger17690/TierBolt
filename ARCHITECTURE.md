# Updated Architecture Specification: Smart Storage Tiering & RAMDisk Accelerator

## 1. Tech Stack & Architecture
* **Core Engine & Privileged Service:** Rust (`windows` crate, `rusqlite`, `blake3`, `tokio`)
* **Frontend UI:** Tauri v2 (TypeScript + TailwindCSS)
* **Process Split (Zero-UAC Friction):**
  1. `ui_app.exe` (Tauri GUI - Standard User Mode): Handles UI, settings, and user interactions.
  2. `tier_service.exe` (Windows Background Service - `LOCAL SYSTEM`): Performs privileged operations (`CreateSymbolicLinkW`, WOF compression, RAMDisk mounting) via a secured local Named Pipe (`\\.\pipe\SmartTierIPC`).
  3. *Fallback Mode:* If running in Portable mode without the service, check `SeCreateSymbolicLinkPrivilege` and guide the user to enable Windows Developer Mode via `ms-settings:developers`.

---

## 2. Fail-Safe & Crash Recovery Engine (Write-Ahead Journal)
Use SQLite with `PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;` to log every file transfer step before execution:

### Atomic Tiering State Machine (HDD -> SSD)
1. `INIT`: Record `tx_id`, `source_path` (HDD), `target_path` (SSD), `operation = BOOST`.
2. `COPYING`: Stream-copy `source_path` to `target_path.tmp_copy` while computing `BLAKE3` hash on the fly.
3. `VERIFIED`: Verify file size & `BLAKE3` hash match `source_path`. Rename `target_path.tmp_copy` -> `target_path`.
4. `BACKUP_RENAMED`: Rename `source_path` -> `source_path.tier_bak`.
5. `SYMLINK_CREATED`: Call `CreateSymbolicLinkW` at `source_path` pointing to `target_path`.
6. `COMPLETED`: Open `source_path` to verify symlink read access, delete `source_path.tier_bak`, and mark transaction `COMPLETED`.

### Startup Crash-Recovery Routine
On service/app startup, query all transactions where `state != 'COMPLETED'`:
* If `state IN ('INIT', 'COPYING')`: Delete `target_path.tmp_copy` if it exists; mark `ROLLED_BACK`.
* If `state IN ('VERIFIED', 'BACKUP_RENAMED')`: If `source_path.tier_bak` exists, rename it back to `source_path`; delete `target_path`; mark `ROLLED_BACK`.
* If `state == 'SYMLINK_CREATED'`: Verify if `source_path` (symlink) and `target_path` are valid. If valid, delete `source_path.tier_bak` and mark `COMPLETED`; otherwise, remove symlink, restore `source_path.tier_bak`, and mark `ROLLED_BACK`.

---

## 3. Shader Cache RAMDisk Module
* **Driver Integration:** Interface with `ImDisk` driver (or Windows Virtual Disk API) to mount a volatile RAM volume (e.g., `R:\ShaderCache`).
* **Safety Guardrails:**
  * Enforce minimum system RAM requirement (`>= 16 GB`).
  * Cap maximum RAMDisk size to `15%` of total physical RAM (e.g., max 4 GB on a 32 GB system).
  * Restrict target paths strictly to known Shader Cache directories (e.g., `%LOCALAPPDATA%\NVIDIA\DXCache`, `%LOCALAPPDATA%\AMD\DxCache`, Unreal Engine `Saved\ShaderDebugInfo`, or user-approved cache folders). Never allow Save Game directories.
* **Persistence Sync:**
  * Sync RAMDisk contents back to a persistent backup folder on SSD/HDD on game exit and on Windows shutdown/logoff (`SERVICE_CONTROL_PRESHUTDOWN` / `WM_QUERYENDSESSION`).
  * Restore persisted shader files back into RAMDisk on system boot to prevent shader compilation stutter.

---

## 4. Optional AI Module (`tier-ai` — Offline-First & BYOK)
* **Decoupled Architecture:** `tier-ai` resides in the TypeScript/Tauri frontend layer (`@google/genai` >= 3.8.0) and never blocks `tier-core` or `tier-service`. All storage tiering, compression, crash recovery, and RAMDisk operations remain 100% functional offline.
* **Stateless & Privacy-Safe (`store: false`):** Every Gemini API call uses `ai.interactions.create(..., { store: false })` so directory trees and diagnostic logs are not retained server-side.
* **Privacy Sanitizer (`sanitizeDirectoryTree`):**
  * Masks Windows/Unix OS usernames (`C:\Users\<name>` -> `C:\Users\***`, `/Users/<name>` -> `/Users/***`, `/home/<name>` -> `/home/***`).
  * Strips absolute roots to relative paths, caps directory depth (default `4`), and caps max entries (default `200`) and payload size (default `12,000` chars).
* **Structured Output Contract (`classifyProjectAssets`):** Uses `gemini-4-hydrogen` with JSON Schema `response_format` to return a typed profile (`gameEngine`, `excludeDirs`, `boostExtensions`, `recommendedCompression`) directly consumable by Rust/Tauri commands, with deterministic offline fallback when no `GEMINI_API_KEY` is present.
* **Diagnostics Explainer (`explainDiagnosticError`):** Uses `gemini-3.5-flash-lite` to convert Windows API, SQLite WAL recovery, and ImDisk error logs (sanitized before sending) into clear Thai explanations and fix steps, with offline fallback.

---

## 5. Updated Implementation Steps for AI Agent
1. **Scaffold Monorepo:** Create a Cargo workspace with `tier-core` (shared logic, SQLite WAL journal, BLAKE3 verifier), `tier-service` (Windows Service + Named Pipe server), `tier-ui` (Tauri v2 frontend + IPC client), and `tier-ai` (optional `@google/genai` TypeScript module).
2. **Implement Crash Recovery & Atomic Mover:** Build the state machine and simulate mid-transfer process kills to verify zero data loss.
3. **Implement Compression & Process Watcher:** Add `DeviceIoControl` (`FSCTL_SET_COMPRESSION` / WOF `XPRESS8K`) and background process monitoring with 48h LRU eviction.
4. **Implement RAMDisk Manager:** Add ImDisk CLI/API wrapper, RAM safety checks, Symlink redirection for Shader Cache folders, and shutdown persistence hooks.
5. **Build Tauri UI:** Create views for Storage Dashboard, Game/Media Library, RAMDisk Manager, and Settings.
