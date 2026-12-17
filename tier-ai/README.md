# `@tierbolt/tier-ai`

Optional, **Offline-First & BYOK** Gemini API module for **TierBolt**.

## Features
- **Privacy Sanitizer (`sanitizeDirectoryTree`, `maskUserInPath`)**: Masks OS usernames (`C:\Users\***`), strips absolute roots, and caps tree depth and payload size before any API call.
- **Smart Asset & Safety Classifier (`classifyProjectAssets`)**: Uses `gemini-4-hydrogen` with Structured Output (JSON Schema) and `store: false` to detect game engines/media projects, protected Anti-Cheat folders, SSD boost extensions, and Windows compression recommendations (`XPRESS8K` | `LZX` | `NONE`).
- **Smart Diagnostics & Recovery Explainer (`explainDiagnosticError`)**: Uses `gemini-3.5-flash-lite` to translate Windows API (`CreateSymbolicLinkW`), SQLite WAL Crash Recovery, and ImDisk RAMDisk errors into clear Thai explanations and fix steps.
- **100% Offline Fallback**: If `GEMINI_API_KEY` is not set (or `enabled: false`), both functions automatically return deterministic offline results with zero network dependency.

## Quick Start

```bash
cd tier-ai
npm install
cp .env.example .env   # Optional: add GEMINI_API_KEY for live Gemini calls
npm run build
npm run demo
```
