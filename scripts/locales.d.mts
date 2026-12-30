export function pageWords(): { keys: Set<string>; bare: string[] };
export function backendWords(): Set<string>;
export const dictionaries: { dir: string; keys: () => Set<string> }[];
export function words(
  dir: string,
  locale: "en" | "zh-Hant",
): Record<string, string>;
export function traditional(): Promise<(key: string) => string>;
