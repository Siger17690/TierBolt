# Project Specification: Smart Storage Tiering & Game/Media Accelerator (Windows 11)

## 1. Project Overview
Build a lightweight, high-performance Windows 11 desktop utility that accelerates loading times for PC games and video editing projects stored on slow HDDs by dynamically tiering heavy asset files to a fast SSD and applying native Windows transparent file compression—without triggering Anti-Cheat systems or risking user data loss.

### Target Tech Stack (Recommended)
* **Backend / Core Engine:** Rust (for memory safety, high-speed file I/O, and direct Windows API bindings via the `windows` crate).
* **Frontend / UI:** Tauri v2 (HTML/TypeScript/TailwindCSS or React/Svelte) for a modern, low-RAM footprint desktop interface.
* **Local Database / State:** SQLite (`rusqlite`) or atomic JSON state files for tracking tiered files, LRU timestamps, and crash-recovery journals.

---

## 2. Core Functional Requirements

### Feature A: Smart Asset Classification & File Scanner
When a user adds a Game folder or Video Project folder, scan the directory tree and classify files using a multi-layer filter:
1. **Whitelist (Target Extensions):**
   * *Gaming Assets:* `.pak`, `.vpk`, `.archive`, `.ucas`, `.utoc`, `.cas`, `.ba2`, `.bsa`, `.big`, `.pck`, `.obb`, `.bundle`
   * *Video Editing Media:* `.mp4`, `.mov`, `.mkv`, `.mxf`, `.braw`, `.r3d`, `.wav`, `.avi`
2. **Blacklist (Strict Exclusions - NEVER move or compress):**
   * *Executable & Config Extensions:* `.exe`, `.dll`, `.sys`, `.bat`, `.cmd`, `.ps1`, `.ini`, `.cfg`, `.json`, `.xml`, `.manifest`
   * *Protected Directories:* `EasyAntiCheat`, `BattlEye`, `Vanguard`, `GameGuard`, `Binaries`, `Engine`, `Redist`, `_CommonRedist`, `.git`
3. **Size Threshold Filter:**
   * Only select files larger than a user-configurable threshold (Default: `100 MB`) to avoid symbolic link overhead on thousands of tiny files.
4. **SSD Quota Management:**
   * Allow the user to set a dedicated SSD cache directory (e.g., `C:\SmartTierCache`) and a maximum storage quota (e.g., `50 GB`).
   * Prioritize larger files first (`Largest-First`) when space is constrained.

### Feature B: Atomic File Tiering (HDD <-> SSD via Symbolic Links)
Move selected heavy assets to the SSD cache while keeping the original file paths intact via NTFS Symbolic Links (`CreateSymbolicLinkW`).
* **Boost (Move HDD -> SSD) Atomic Flow:**
  1. **File Lock Check:** Attempt to open the target file with exclusive access (`FILE_SHARE_NONE`). If locked (e.g., Steam is updating or game is running), abort safely.
  2. **Copy & Verify:** Stream-copy the file to `<SSD_Cache_Dir>/<Project_ID>/<Relative_Path>`. Verify file size and fast checksum (e.g., `xxHash` or `BLAKE3`).
  3. **Backup Rename:** Rename original file on HDD to `<filename>.tier_bak`.
  4. **Create Symlink:** Create an NTFS file symbolic link at the original HDD path pointing to the SSD cached file.
  5. **Cleanup:** Verify the symlink resolves and is readable, then delete `<filename>.tier_bak` (unless user enabled "Keep HDD Backup" mode).
* **Restore / Evict (Move SSD -> HDD) Atomic Flow:**
  1. Copy file from SSD back to HDD as `<filename>.tier_restore`.
  2. Verify integrity against the SSD copy.
  3. Remove the Symbolic Link on HDD.
  4. Rename `<filename>.tier_restore` to the original `<filename>`.
  5. Delete the cached file from SSD to reclaim space.

### Feature C: Native Windows Transparent Compression (HDD Optimization)
Integrate Windows native file compression API (`FSCTL_SET_COMPRESSION` / `WOF_FILE_COMPRESSION` via `DeviceIoControl` or `compact.exe` wrapper) for files remaining on the HDD:
* Support algorithms: `XPRESS4K`, `XPRESS8K` (Default - best speed/ratio balance), `XPRESS16K`, and `LZX`.
* Strictly respect the same **Blacklist** (never compress `.exe`, `.dll`, or Anti-Cheat directories).
* Display estimated vs. actual disk space saved and read-speed improvement metrics.

### Feature D: Background Process Watcher & Smart LRU Eviction
* **Process Watcher:** Monitor active processes (via `winapi` / `sysinfo` polling every 3s or WMI `Win32_ProcessStartTrace`).
* **Auto-Boost Trigger (Optional):** When a registered game `.exe` launches, update its `last_accessed` timestamp and ensure its tiered assets are on the SSD.
* **Cooldown & LRU Eviction:** Do NOT immediately move files back to HDD when a game closes (to prevent unnecessary SSD TBW wear). Instead:
  * Retain files on SSD until either a user-defined cooldown expires (e.g., `48 hours` of inactivity) OR the SSD cache quota is full and a newer game/project needs space (evict Least Recently Used items first).

### Feature E: Optional AI Assistant (Gemini API — Offline-First & BYOK)
* **Offline-First Core:** All core TierBolt features (Features A–D, Crash Recovery, RAMDisk) MUST operate 100% offline without requiring an internet connection or API key.
* **BYOK (Bring Your Own Key):** AI features are strictly optional (disabled by default) and powered by the user's own `GEMINI_API_KEY` configured in Settings or `.env`. When no key is configured or AI is disabled, TierBolt automatically falls back to deterministic offline rules.
* **E1 — AI Smart Asset & Safety Classifier (`gemini-4-hydrogen`):**
  * Uses **Structured Output (JSON Schema)** to analyze a privacy-sanitized directory tree (relative paths, file extensions, and file sizes only—never file contents; OS usernames masked as `C:\Users\***`; depth and payload capped).
  * Returns a Rust/Tauri-ready profile: detected `gameEngine`, `excludeDirs` (Anti-Cheat / protected folders), `boostExtensions`, and `recommendedCompression` (`XPRESS8K` | `LZX` | `NONE`).
* **E2 — Smart Diagnostics & Recovery Explainer (`gemini-3.5-flash-lite`):**
  * Translates Windows API errors (e.g., `CreateSymbolicLinkW`, UAC), SQLite WAL Crash Recovery logs, and ImDisk RAMDisk errors into clear Thai explanations and step-by-step troubleshooting instructions.

---

## 3. Safety, Privileges & Crash Recovery (Mandatory)

### 1. Write-Ahead Journal (Crash / Power-Loss Recovery)
Before every file operation, log the transaction state to a persistent SQLite/JSON journal (`PENDING_COPY`, `COPIED`, `RENAMED_BAK`, `SYMLINK_CREATED`, `COMPLETED`).
* On application startup, scan the journal for incomplete transactions.
* Automatically roll back interrupted operations (e.g., delete partial SSD copies, restore `.tier_bak` files) so the user's game/project never breaks after a power outage.

### 2. Windows Symbolic Link Privilege Handling
On Windows 11, `CreateSymbolicLinkW` requires either `SeCreateSymbolicLinkPrivilege` (Elevated Admin) OR **Windows Developer Mode** enabled.
* At startup, test symlink creation in a temp folder.
* If permission is denied, display a clear UI prompt guiding the user to either:
  1. Enable **Windows Developer Mode** (so the app runs without UAC prompts), OR
  2. Relaunch/elevate a helper worker with Administrator privileges only during file-move operations.

---

## 4. UI / UX Requirements
1. **Dashboard View:**
   * Visual storage bars showing **HDD Space**, **SSD Cache Quota Usage** (Used vs. Free), and **SSD Health/TBW Written** by the app.
   * Quick summary of currently boosted games/projects.
2. **Library / Project Manager:**
   * Button to add a Game folder (with auto-detection for Steam/Epic libraries) or Custom Video Project folder.
   * Per-item status badge: `On HDD`, `Compressed (XPRESS8K)`, `Boosted on SSD`, or `Transferring...` (with real-time MB/s speed and progress bar).
   * One-click **"Boost to SSD"** and **"Restore to HDD"** buttons.
3. **Settings View:**
   * Select SSD Cache folder path & Max Quota slider (GB).
   * Configure minimum file size threshold (default 100 MB).
   * Toggle Auto-Watcher & LRU Eviction cooldown timer.
   * Custom extension Whitelist/Blacklist editor.
   * **Optional AI Assistant (BYOK):** Enable/Disable toggle, local `GEMINI_API_KEY` input (stored securely on-device), and a Privacy Sanitization notice explaining that only masked relative paths, extensions, and file sizes are sent when enabled.

---

## 5. Development Milestones for AI Agent
* **Step 1:** Initialize Tauri v2 + Rust workspace, set up SQLite state schema, and implement the Symlink privilege checker.
* **Step 2:** Build the File Scanner module with Whitelist/Blacklist filtering and size calculation.
* **Step 3:** Implement the Atomic Tiering Engine (Boost & Restore) with checksum verification and the Crash Recovery Journal.
* **Step 4:** Integrate Windows Transparent Compression (`XPRESS8K` / `LZX`) and Process Watcher + LRU Eviction scheduler.
* **Step 5:** Build the frontend dashboard, progress bars, and settings UI connected via Tauri commands/events, and integrate the optional `tier-ai` TypeScript module.
