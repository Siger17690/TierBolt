export interface FileEntry {
  path: string;
  sizeBytes: number;
  isDirectory?: boolean;
}

export interface SanitizedFileEntry {
  relativePath: string;
  extension: string;
  sizeMB: number;
}

export interface SanitizeOptions {
  rootPath?: string;
  maxDepth?: number;
  maxEntries?: number;
  maxPayloadChars?: number;
}

export interface SanitizedTreeResult {
  sanitizedRoot: string;
  entries: SanitizedFileEntry[];
  truncated: boolean;
}

export type CompressionAlgorithm = 'XPRESS8K' | 'LZX' | 'NONE';

export interface AssetClassificationResult {
  gameEngine: string;
  excludeDirs: string[];
  boostExtensions: string[];
  recommendedCompression: CompressionAlgorithm;
  reasoning: string;
  source: 'gemini' | 'offline-fallback';
}

export type DiagnosticCategory =
  | 'SYMLINK_PRIVILEGE'
  | 'SQLITE_RECOVERY'
  | 'IMDISK_RAMDISK'
  | 'WINDOWS_IO'
  | 'OTHER';

export interface DiagnosticContext {
  category: DiagnosticCategory;
  errorCode?: string;
  rawLog: string;
  operation?: string;
}

export interface DiagnosticExplanation {
  summaryTh: string;
  possibleCauseTh: string;
  fixStepsTh: string[];
  severity: 'low' | 'medium' | 'high';
  source: 'gemini' | 'offline-fallback';
}

export interface TierAiOptions {
  apiKey?: string;
  enabled?: boolean;
}
