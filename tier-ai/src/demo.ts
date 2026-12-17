import 'dotenv/config';
import {
  classifyProjectAssets,
  explainDiagnosticError,
  sanitizeDirectoryTree,
  type FileEntry,
} from './index.js';

const sampleRoot = 'C:\\Users\\zaqws\\Games\\CyberStrikeUE5';
const sampleFiles: FileEntry[] = [
  {
    path: `${sampleRoot}\\CyberStrike\\Content\\Paks\\pakchunk0-Windows.pak`,
    sizeBytes: 4_500_000_000,
  },
  {
    path: `${sampleRoot}\\CyberStrike\\Content\\Paks\\pakchunk0-Windows.ucas`,
    sizeBytes: 8_200_000_000,
  },
  {
    path: `${sampleRoot}\\CyberStrike\\Content\\Paks\\pakchunk0-Windows.utoc`,
    sizeBytes: 120_000_000,
  },
  {
    path: `${sampleRoot}\\EasyAntiCheat\\EasyAntiCheat_EOS.exe`,
    sizeBytes: 12_000_000,
  },
  {
    path: `${sampleRoot}\\CyberStrike\\Binaries\\Win64\\CyberStrike-Win64-Shipping.exe`,
    sizeBytes: 145_000_000,
  },
  {
    path: `${sampleRoot}\\Engine\\Binaries\\ThirdParty\\PhysX3.dll`,
    sizeBytes: 8_500_000,
  },
];

async function main() {
  console.log('=== 1. Privacy Sanitization Demo ===');
  const sanitized = sanitizeDirectoryTree(sampleFiles, {
    rootPath: sampleRoot,
    maxDepth: 5,
  });
  console.log(JSON.stringify(sanitized, null, 2));

  console.log('\n=== 2. Smart Asset & Safety Classifier ===');
  const classification = await classifyProjectAssets(sampleFiles, {
    rootPath: sampleRoot,
    maxDepth: 5,
  });
  console.log(JSON.stringify(classification, null, 2));

  console.log('\n=== 3. Smart Diagnostics & Recovery Explainer ===');
  const explanation = await explainDiagnosticError({
    category: 'SYMLINK_PRIVILEGE',
    errorCode: '1314',
    operation: 'CreateSymbolicLinkW',
    rawLog:
      'CreateSymbolicLinkW failed for C:\\Users\\zaqws\\Games\\CyberStrikeUE5\\pakchunk0-Windows.pak: ERROR_PRIVILEGE_NOT_HELD (1314)',
  });
  console.log(JSON.stringify(explanation, null, 2));
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
