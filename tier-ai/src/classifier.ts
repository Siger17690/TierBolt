import { GoogleGenAI } from '@google/genai';
import { sanitizeDirectoryTree } from './sanitizer.js';
import type {
  AssetClassificationResult,
  FileEntry,
  SanitizeOptions,
  SanitizedFileEntry,
  TierAiOptions,
} from './types.js';

const STATIC_PROTECTED_DIRS = [
  'EasyAntiCheat',
  'BattlEye',
  'Vanguard',
  'GameGuard',
  'Binaries',
  'Engine',
  'Redist',
  '_CommonRedist',
  '.git',
];

const DEFAULT_BOOST_EXTENSIONS = [
  '.pak',
  '.vpk',
  '.archive',
  '.ucas',
  '.utoc',
  '.cas',
  '.ba2',
  '.bsa',
  '.big',
  '.pck',
  '.obb',
  '.bundle',
  '.assets',
  '.unity3d',
  '.resource',
  '.grp',
  '.chk',
  '.bin',
  '.blk',
  '.bank',
  '.cpk',
  '.awb',
  '.usm',
  '.dat',
  '.mp4',
  '.mov',
  '.mkv',
  '.mxf',
  '.braw',
  '.r3d',
  '.wav',
  '.avi',
];

const ASSET_CLASSIFICATION_SCHEMA = {
  type: 'object',
  properties: {
    gameEngine: {
      type: 'string',
      description:
        'Detected game engine or media project type (e.g., Unreal Engine 5, Unity, Source 2, Video Editing Project, Unknown).',
    },
    excludeDirs: {
      type: 'array',
      items: { type: 'string' },
      description:
        'Directory names or relative paths that MUST be excluded from tiering and compression (Anti-Cheat, Binaries, Engine, Redist).',
    },
    boostExtensions: {
      type: 'array',
      items: { type: 'string' },
      description:
        'File extensions (lowercase with leading dot) safe and beneficial to boost to SSD.',
    },
    recommendedCompression: {
      type: 'string',
      enum: ['XPRESS8K', 'LZX', 'NONE'],
      description:
        'Recommended Windows transparent compression algorithm for files remaining on HDD.',
    },
    reasoning: {
      type: 'string',
      description:
        'Brief technical justification for engine detection, exclusions, and compression choice.',
    },
  },
  required: [
    'gameEngine',
    'excludeDirs',
    'boostExtensions',
    'recommendedCompression',
    'reasoning',
  ],
};

function resolveApiKey(options?: TierAiOptions): string | undefined {
  if (options?.enabled === false) return undefined;
  const key = options?.apiKey ?? process.env.GEMINI_API_KEY;
  return key && key.trim().length > 0 ? key.trim() : undefined;
}

function buildOfflineClassification(
  sanitizedEntries: SanitizedFileEntry[],
): AssetClassificationResult {
  const paths = sanitizedEntries.map((e) => e.relativePath.toLowerCase());
  const exts = new Set(sanitizedEntries.map((e) => e.extension).filter(Boolean));

  let gameEngine = 'Unknown / General';
  if (exts.has('.ucas') || exts.has('.utoc') || paths.some((p) => p.includes('content/paks'))) {
    gameEngine = 'Unreal Engine';
  } else if (paths.some((p) => p.includes('_data/')) || exts.has('.bundle')) {
    gameEngine = 'Unity';
  } else if (exts.has('.vpk')) {
    gameEngine = 'Source / Source 2';
  } else if (
    exts.has('.braw') ||
    exts.has('.r3d') ||
    exts.has('.mxf') ||
    exts.has('.mov') ||
    exts.has('.mp4')
  ) {
    gameEngine = 'Video Editing Project';
  }

  const detectedExcludes = new Set<string>(STATIC_PROTECTED_DIRS);
  for (const entry of sanitizedEntries) {
    const parts = entry.relativePath.split('/');
    for (const part of parts) {
      if (/anti[-_]?cheat|battleye|vanguard|gameguard/i.test(part)) {
        detectedExcludes.add(part);
      }
    }
  }

  const boostExtensions = DEFAULT_BOOST_EXTENSIONS.filter((ext) => exts.has(ext));
  const recommendedCompression =
    gameEngine === 'Video Editing Project' ? 'NONE' : 'XPRESS8K';

  return {
    gameEngine,
    excludeDirs: Array.from(detectedExcludes),
    boostExtensions:
      boostExtensions.length > 0 ? boostExtensions : ['.pak', '.ucas', '.mp4'],
    recommendedCompression,
    reasoning:
      'Offline heuristic classification based on TierBolt static whitelist/blacklist and file extension signatures.',
    source: 'offline-fallback',
  };
}

/**
 * Classifies a game or video project's directory tree using Gemini Structured Output
 * (`gemini-4-hydrogen`) when enabled with a BYOK key, or deterministic offline rules otherwise.
 */
export async function classifyProjectAssets(
  entries: FileEntry[],
  options: TierAiOptions & SanitizeOptions = {},
): Promise<AssetClassificationResult> {
  const sanitized = sanitizeDirectoryTree(entries, options);
  const apiKey = resolveApiKey(options);

  if (!apiKey) {
    return buildOfflineClassification(sanitized.entries);
  }

  try {
    const ai = new GoogleGenAI({ apiKey });
    const response = await ai.interactions.create({
      model: 'gemini-4-hydrogen',
      store: false,
      system_instruction:
        'You are a Windows storage tiering and game/media asset safety expert for TierBolt. ' +
        'Analyze the sanitized file list (no file contents) and identify the engine/project type, ' +
        'directories to strictly exclude (Anti-Cheat, Binaries, Engine, Redist), heavy asset extensions safe to boost to SSD, ' +
        'and the best Windows transparent compression algorithm (XPRESS8K for general game assets, LZX for cold uncompressed data, NONE for already-compressed video/media like MP4/BRAW).',
      input: JSON.stringify({
        sanitizedRoot: sanitized.sanitizedRoot,
        truncated: sanitized.truncated,
        files: sanitized.entries,
      }),
      response_format: {
        type: 'text',
        mime_type: 'application/json',
        schema: ASSET_CLASSIFICATION_SCHEMA,
      },
    });

    if (!response.output_text) {
      return buildOfflineClassification(sanitized.entries);
    }

    const parsed = JSON.parse(response.output_text) as Omit<
      AssetClassificationResult,
      'source'
    >;
    const blockedExts = new Set([
      '.exe', '.dll', '.sys', '.bat', '.cmd', '.ps1',
      '.ini', '.cfg', '.json', '.xml', '.manifest',
    ]);
    const safeExcludeDirs = Array.from(
      new Set([
        ...STATIC_PROTECTED_DIRS,
        ...(Array.isArray(parsed.excludeDirs) ? parsed.excludeDirs : []),
      ]),
    );
    const safeBoostExtensions = (
      Array.isArray(parsed.boostExtensions) ? parsed.boostExtensions : []
    )
      .map((e) => e.trim().toLowerCase())
      .filter((e) => e.startsWith('.') && !blockedExts.has(e));

    const allowedCompression = new Set([
      'XPRESS4K',
      'XPRESS8K',
      'XPRESS16K',
      'LZX',
      'NONE',
    ]);
    const safeCompression = allowedCompression.has(parsed.recommendedCompression)
      ? parsed.recommendedCompression
      : 'XPRESS8K';

    return {
      ...parsed,
      excludeDirs: safeExcludeDirs,
      boostExtensions:
        safeBoostExtensions.length > 0 ? safeBoostExtensions : ['.pak', '.ucas', '.mp4'],
      recommendedCompression: safeCompression,
      source: 'gemini',
    };
  } catch {
    return buildOfflineClassification(sanitized.entries);
  }
}
