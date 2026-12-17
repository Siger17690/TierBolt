import { GoogleGenAI } from '@google/genai';
import { maskUserInPath } from './sanitizer.js';
import type {
  DiagnosticContext,
  DiagnosticExplanation,
  TierAiOptions,
} from './types.js';

const DIAGNOSTIC_EXPLANATION_SCHEMA = {
  type: 'object',
  properties: {
    summaryTh: {
      type: 'string',
      description: 'Short, clear summary of the error in Thai.',
    },
    possibleCauseTh: {
      type: 'string',
      description: 'Likely root cause explained in plain Thai.',
    },
    fixStepsTh: {
      type: 'array',
      items: { type: 'string' },
      description: 'Actionable step-by-step instructions in Thai to resolve the issue.',
    },
    severity: {
      type: 'string',
      enum: ['low', 'medium', 'high'],
    },
  },
  required: ['summaryTh', 'possibleCauseTh', 'fixStepsTh', 'severity'],
};

function resolveApiKey(options?: TierAiOptions): string | undefined {
  if (options?.enabled === false) return undefined;
  const key = options?.apiKey ?? process.env.GEMINI_API_KEY;
  return key && key.trim().length > 0 ? key.trim() : undefined;
}

function buildOfflineExplanation(
  context: DiagnosticContext,
): DiagnosticExplanation {
  switch (context.category) {
    case 'SYMLINK_PRIVILEGE':
      return {
        summaryTh:
          'ไม่สามารถสร้าง Symbolic Link (Symlink) บน Windows ได้เนื่องจากสิทธิ์ไม่เพียงพอ',
        possibleCauseTh:
          'Windows 11 ต้องการสิทธิ์ Administrator (SeCreateSymbolicLinkPrivilege) หรือต้องเปิดใช้งาน Windows Developer Mode ก่อนจึงจะสร้าง Symlink ได้',
        fixStepsTh: [
          'เปิด Settings > System > For developers (หรือรัน ms-settings:developers) แล้วเปิด Developer Mode',
          'หรือรันบริการ tier_service.exe ด้วยสิทธิ์ Local System / Administrator',
          'ลองกด Boost ใหม่อีกครั้งหลังเปิดสิทธิ์เรียบร้อยแล้ว',
        ],
        severity: 'medium',
        source: 'offline-fallback',
      };

    case 'SQLITE_RECOVERY':
      return {
        summaryTh:
          'ตรวจพบรายการย้ายไฟล์ที่ค้างอยู่จากการปิดโปรแกรมกะทันหัน (Crash Recovery)',
        possibleCauseTh:
          'ระบบ SQLite WAL Journal ตรวจพบ Transaction ที่ยังไม่ถึงสถานะ COMPLETED จึงต้องตรวจสอบและกู้คืนไฟล์ต้นฉบับ',
        fixStepsTh: [
          'รอให้ TierBolt รันขั้นตอน Startup Crash-Recovery ให้เสร็จสมบูรณ์',
          'ตรวจสอบว่าไดรฟ์ HDD และ SSD เชื่อมต่ออยู่และไม่ถูกตั้งเป็น Read-Only',
          'ห้ามลบไฟล์ .tier_bak หรือ .tmp_copy ด้วยตนเองระหว่างที่ระบบกำลังกู้คืน',
        ],
        severity: 'high',
        source: 'offline-fallback',
      };

    case 'IMDISK_RAMDISK':
      return {
        summaryTh: 'เกิดข้อผิดพลาดในการจัดการ Shader Cache RAMDisk ผ่าน ImDisk',
        possibleCauseTh:
          'อาจยังไม่ได้ติดตั้งไดรเวอร์ ImDisk, พื้นที่ RAM คงเหลือไม่เพียงพอ (< 16 GB หรือเกินโควตา 15%), หรือไดรฟ์อักษรที่เลือกถูกใช้งานอยู่',
        fixStepsTh: [
          'ตรวจสอบว่าติดตั้ง ImDisk Virtual Disk Driver บน Windows 11 แล้ว',
          'ลดขนาด RAMDisk ให้ไม่เกิน 15% ของ RAM เครื่องทั้งหมด',
          'เปลี่ยนตัวอักษรไดรฟ์ (เช่น R:) หากมีอุปกรณ์อื่นใช้งานอยู่',
        ],
        severity: 'medium',
        source: 'offline-fallback',
      };

    default:
      return {
        summaryTh: 'เกิดข้อผิดพลาดในการเข้าถึงไฟล์หรือระบบ I/O ของ Windows',
        possibleCauseTh:
          'ไฟล์ปลายทางอาจกำลังถูกใช้งานโดยเกม, Steam, หรือโปรแกรมอื่นอยู่ (File Lock) หรือพื้นที่ดิสก์ไม่เพียงพอ',
        fixStepsTh: [
          'ปิดเกมหรือ Launcher (เช่น Steam, Epic Games) ที่กำลังอัปเดตหรือใช้งานโฟลเดอร์นั้นอยู่',
          'ตรวจสอบพื้นที่ว่างบน SSD Cache และ HDD ปลายทาง',
          'ลองดำเนินการใหม่อีกครั้ง',
        ],
        severity: 'medium',
        source: 'offline-fallback',
      };
  }
}

/**
 * Explains Windows API, SQLite WAL Crash Recovery, or ImDisk errors in plain Thai
 * using `gemini-3.5-flash-lite` when BYOK is configured, with full offline fallback.
 */
export async function explainDiagnosticError(
  context: DiagnosticContext,
  options: TierAiOptions = {},
): Promise<DiagnosticExplanation> {
  const sanitizedContext: DiagnosticContext = {
    ...context,
    errorCode: context.errorCode ? maskUserInPath(context.errorCode) : context.errorCode,
    operation: context.operation ? maskUserInPath(context.operation) : context.operation,
    rawLog: maskUserInPath(context.rawLog).slice(0, 4000),
  };

  const apiKey = resolveApiKey(options);
  if (!apiKey) {
    return buildOfflineExplanation(sanitizedContext);
  }

  try {
    const ai = new GoogleGenAI({ apiKey });
    const response = await ai.interactions.create({
      model: 'gemini-3.5-flash-lite',
      store: false,
      system_instruction:
        'You are a Windows 11 systems & storage diagnostic assistant for TierBolt. ' +
        'Translate the technical error log into clear, accurate, non-alarming Thai explanations with practical fix steps. ' +
        'Never invent system commands that could delete user game files.',
      input: JSON.stringify(sanitizedContext),
      response_format: {
        type: 'text',
        mime_type: 'application/json',
        schema: DIAGNOSTIC_EXPLANATION_SCHEMA,
      },
    });

    if (!response.output_text) {
      return buildOfflineExplanation(sanitizedContext);
    }

    const parsed = JSON.parse(response.output_text) as Omit<
      DiagnosticExplanation,
      'source'
    >;
    const allowedSeverity = new Set(['low', 'medium', 'high', 'critical']);
    const safeSeverity = allowedSeverity.has(parsed.severity)
      ? parsed.severity
      : 'medium';
    return {
      ...parsed,
      severity: safeSeverity,
      source: 'gemini',
    };
  } catch {
    return buildOfflineExplanation(sanitizedContext);
  }
}
