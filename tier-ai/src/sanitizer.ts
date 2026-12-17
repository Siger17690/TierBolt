import type {
  FileEntry,
  SanitizedFileEntry,
  SanitizedTreeResult,
  SanitizeOptions,
} from './types.js';

const DEFAULT_MAX_DEPTH = 4;
const DEFAULT_MAX_ENTRIES = 200;
const DEFAULT_MAX_PAYLOAD_CHARS = 12_000;

/**
 * Masks OS usernames in Windows and Unix paths so PII is never sent to external APIs.
 */
export function maskUserInPath(inputPath: string): string {
  return inputPath
    .replace(/(\\\\\?\\[A-Za-z]:\\Users\\)([^\\]+)/gi, '$1***')
    .replace(/([A-Za-z]:\\Users\\)([^\\]+)/gi, '$1***')
    .replace(/([A-Za-z]:\/Users\/)([^/]+)/gi, '$1***')
    .replace(/(\/Users\/)([^/]+)/g, '$1***')
    .replace(/(\/home\/)([^/]+)/g, '$1***');
}

function normalizeSlashes(p: string): string {
  return p.replace(/\\/g, '/').replace(/\/+$/, '');
}

function extractExtension(relativePath: string): string {
  const fileName = relativePath.split('/').pop() ?? '';
  const dotIdx = fileName.lastIndexOf('.');
  if (dotIdx <= 0) return '';
  return fileName.slice(dotIdx).toLowerCase();
}

/**
 * Sanitizes a directory tree before sending to Gemini:
 * - Strips rootPath to relative paths
 * - Masks any remaining OS usernames
 * - Filters out directories deeper than maxDepth
 * - Sorts largest files first and caps entry count and JSON payload size
 */
export function sanitizeDirectoryTree(
  entries: FileEntry[],
  options: SanitizeOptions = {},
): SanitizedTreeResult {
  const maxDepth = options.maxDepth ?? DEFAULT_MAX_DEPTH;
  const maxEntries = options.maxEntries ?? DEFAULT_MAX_ENTRIES;
  const maxPayloadChars = options.maxPayloadChars ?? DEFAULT_MAX_PAYLOAD_CHARS;

  const normalizedRoot = options.rootPath
    ? normalizeSlashes(options.rootPath)
    : '';
  const sanitizedRoot = normalizedRoot
    ? maskUserInPath(normalizedRoot)
    : '<project-root>';

  const normalizedEntries: SanitizedFileEntry[] = [];

  for (const entry of entries) {
    if (entry.isDirectory) continue;

    let rel = normalizeSlashes(entry.path);
    if (
      normalizedRoot &&
      rel.toLowerCase().startsWith(normalizedRoot.toLowerCase() + '/')
    ) {
      rel = rel.slice(normalizedRoot.length + 1);
    } else {
      rel = maskUserInPath(rel);
    }

    const segments = rel.split('/').filter(Boolean);
    if (segments.length > maxDepth) continue;

    const cleanRel = segments.join('/');
    normalizedEntries.push({
      relativePath: cleanRel,
      extension: extractExtension(cleanRel),
      sizeMB: Number((entry.sizeBytes / (1024 * 1024)).toFixed(2)),
    });
  }

  // Prioritize largest assets so heavy files are always represented within budget
  normalizedEntries.sort((a, b) => b.sizeMB - a.sizeMB);

  const capped: SanitizedFileEntry[] = [];
  let truncated = false;
  let runningChars = 2; // "[]"

  for (const item of normalizedEntries) {
    if (capped.length >= maxEntries) {
      truncated = true;
      break;
    }
    const serializedLen = JSON.stringify(item).length + 1;
    if (runningChars + serializedLen > maxPayloadChars) {
      truncated = true;
      break;
    }
    capped.push(item);
    runningChars += serializedLen;
  }

  return {
    sanitizedRoot,
    entries: capped,
    truncated,
  };
}
