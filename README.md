# TierBolt

**Smart Storage Tiering, Game/Media Accelerator & Shader Cache RAMDisk for Windows 11.**

TierBolt lets you keep large games and 4K video projects stored on high-capacity HDDs while automatically copying heavy asset files (`.pak`, `.ucas`, `.vpk`, `.braw`, `.mov`, etc.) to a fast NVMe/SATA SSD cache linked seamlessly via **NTFS Symbolic Links** — with **BLAKE3 integrity verification**, **SQLite WAL crash recovery**, and **SSD TBW lifespan guardrails**.

---

## Key Features

- **Atomic SSD Cache Copy & NTFS Symlinks**
  - Copies only heavy asset files (> 100 MB by default) into per-game cache folders (`C:\SmartTierCache\<GameName>\...`) while keeping executables, configs, and Anti-Cheat directories untouched on HDD.
  - Verifies every copied file with **BLAKE3** before creating symlinks and logs every state transition in **SQLite WAL (`synchronous=FULL`)** for automatic crash recovery.
- **Smart HDD Game Watcher & Auto-Copy on Exit**
  - Detects games running from HDD across **Steam, Epic Games, GOG, XboxGames**, and **standalone launchers** (such as PlayStone / HoYoPlay / Wuthering Waves).
  - Tracks **Last Played** per game, avoids touching files while the game is running, and automatically copies heavy assets to SSD Cache after the game exits.
- **Partial Boost & Post-Game Quota Notifications**
  - Never auto-evicts other cached games when a new game needs space. Fits as many largest assets as possible within remaining quota and notifies you after exit if increasing your quota is recommended.
  - Includes **Pin Game** protection to exempt favorite games from LRU eviction.
- **Patch & Cache Integrity Validation (`< 1 ms` per file)**
  - Detects when a game update/patch overwrites an NTFS symlink with a real file, automatically cleans up stale SSD cache files to reclaim space, and flags broken symlinks.
- **Real Hardware Detection & 64 MB Drive Benchmark**
  - Identifies NVMe, SATA SSD, USB SSD, and HDD volumes (`FriendlyName`, bus type, speed tier).
  - Runs a **64 MB sequential read/write benchmark** using `FILE_FLAG_NO_BUFFERING` + `FILE_FLAG_WRITE_THROUGH` (4096-byte aligned) to bypass the Windows RAM Page Cache and measure true drive speed.
- **WOF Compression & Shader Cache RAMDisk**
  - Transparent Windows compression (`XPRESS4K` / `XPRESS8K` / `XPRESS16K` / `LZX`) for cold HDD assets.
  - Optional volatile RAMDisk (`imdisk.exe`) for GPU shader caches (requires `>= 16 GB` physical RAM, strictly capped at `15%` of system RAM, with persistence sync on game exit).
- **100% Offline-First Core + Optional BYOK Gemini AI**
  - Every core storage feature works completely offline without an API key.
  - Optional `@tierbolt/tier-ai` module (Bring Your Own `GEMINI_API_KEY`) classifies unknown project folders and translates diagnostic logs into plain-language fixes with `store: false` and automatic username masking (`C:\Users\***`).
- **Portable & Installed Modes + Light / Dark / System Theme**
  - Supports **Installed mode** (`%LOCALAPPDATA%\TierBolt\`) and **Portable mode** (`portable.flag` or `TIERBOLT_PORTABLE=1` → `<exe_dir>\data\`), plus persistent `tierbolt.log` diagnostics.

---

## Safety & SSD Lifespan Guardrails

1. **SSD TBW Protection**: Default LRU cooldown is **72 hours (3 days)** (configurable in Settings; warns if set `< 24h`) to prevent excessive boost/evict write cycles.
2. **15 GB Windows Free-Space Guardrail**: Copying to SSD stops automatically if the target SSD drive has less than **15 GB** of free space.
3. **Anti-Cheat & Executable Protection**: `.exe`, `.dll`, `.sys`, `.ini`, `.cfg`, `EasyAntiCheat`, `BattlEye`, `Vanguard`, `GameGuard`, and `Binaries` are blacklisted from tiering or compression.

---

## Project Structure

```text
TierBolt/
├── Cargo.toml                 # Rust workspace
├── SPEC.md                    # Product & functional specification
├── ARCHITECTURE.md            # System architecture & crash-recovery design
├── tier-core/                 # Core engine: scanner, BLAKE3 mover, SQLite WAL journal & integrity check
├── tier-service/              # Windows background service, Named Pipe IPC, LRU watcher, WOF & RAMDisk
├── tier-ui/                   # Tauri v2 + React 19 + TypeScript + TailwindCSS v4 desktop app
├── tier-ai/                   # Optional BYOK Gemini AI asset classifier & error diagnostics
└── scripts/                   # Windows Service install/uninstall & Portable packaging scripts
```

---

## Quick Start & Build

### Prerequisites (Windows 11)
- **Windows Developer Mode** enabled (`ms-settings:developers`) or Administrator privileges for `CreateSymbolicLinkW`
- **Rust** (stable MSVC toolchain)
- **Node.js** `>= 20`

### 1. Run Core Tests
```powershell
cargo test -p tier-core
cargo check --workspace
```

### 2. Run Desktop App in Development
```powershell
cd tier-ai
npm.cmd install
npm.cmd run build

cd ..\tier-ui
npm.cmd install
npm.cmd run tauri dev
```

### 3. Build Installers & Portable Package
```powershell
cd tier-ui
npm.cmd run tauri build

# Package portable build into target\portable\TierBolt-Portable
cd ..
powershell -ExecutionPolicy Bypass -File .\scripts\package-portable.ps1
```

---

## Documentation
- [SPEC.md](./SPEC.md) — Functional requirements, IPC, and guardrails
- [ARCHITECTURE.md](./ARCHITECTURE.md) — Transaction state machine, symlink safety, and offline/BYOK AI design
