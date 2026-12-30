import { tr } from "./i18n";
// The kinds of request the usage pages tell apart, as the usage database names
// them, and what each is called there.
export type UsageOperation =
  | "model"
  | "compaction"
  | "web_search"
  | "web_fetch"
  | "image_generation"
  | "embedding"
  | "ocr"
  | "asr"
  | "tts"
  | "document_parse";

// Each kind's full name and the short one a filter or badge shows.
export const OPERATION_LABELS: Record<
  UsageOperation,
  { name: string; short: string }
> = {
  model: { name: tr`生成`, short: tr`生成` },
  compaction: { name: tr`压缩`, short: tr`压缩` },
  web_search: { name: tr`网络搜索`, short: tr`搜索` },
  web_fetch: { name: tr`网页抓取`, short: tr`抓取` },
  image_generation: { name: tr`图片生成`, short: tr`图片` },
  embedding: { name: tr`向量嵌入`, short: tr`嵌入` },
  ocr: { name: tr`文字识别`, short: tr`识别` },
  asr: { name: tr`语音转写`, short: tr`转写` },
  tts: { name: tr`语音合成`, short: tr`合成` },
  document_parse: { name: tr`文档解析`, short: tr`解析` },
};

// The requests of a tool a provider runs beside its models: they name no
// model, and a record names them by their kind instead.
export const TOOL_OPERATIONS: ReadonlySet<string> = new Set<UsageOperation>([
  "web_search",
  "web_fetch",
  "ocr",
  "asr",
  "tts",
  "document_parse",
]);

// What a tool's request is charged by where not by the request: the pages
// DeepSeek's OCR and document parsing read, the seconds its ASR heard and the
// characters its TTS was asked to speak.
export type ToolUnit = "page" | "second" | "character";
export const OPERATION_UNITS: Partial<Record<UsageOperation, ToolUnit>> = {
  ocr: "page",
  asr: "second",
  tts: "character",
  document_parse: "page",
};

// The full name of a kind of request other than a model's or a compaction's.
export function operationName(operation: string | null | undefined) {
  return operation && operation !== "model" && operation !== "compaction"
    ? (OPERATION_LABELS[operation as UsageOperation]?.name ?? null)
    : null;
}
