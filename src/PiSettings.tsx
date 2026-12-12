import type { PiFileView } from "./bridge-contracts";

/** The top level of a JSON object, or null where the text holds no object. */
export function piObject(text: string): Record<string, unknown> | null {
  try {
    const value: unknown = JSON.parse(text);
    return value && typeof value === "object" && !Array.isArray(value)
      ? (value as Record<string, unknown>)
      : null;
  } catch {
    return null;
  }
}

/**
 * pi's settings.json at a glance: each top-level key and what it holds. Read
 * only; the form that edits them comes with the configuration work.
 */
export default function PiSettings({ doc }: { doc: PiFileView }) {
  const settings = piObject(doc.text);
  const keys = settings ? Object.keys(settings) : [];
  return (
    <div className="claude-settings">
      <div className="settings-content" aria-label="pi 设置">
        {!settings ? (
          <div className="empty">settings.json 无法解析，请在 JSON 中查看</div>
        ) : keys.length === 0 ? (
          <div className="empty">settings.json 暂无设置</div>
        ) : (
          keys.map((key) => {
            const value = settings[key];
            const shown =
              typeof value === "string" ? value : JSON.stringify(value);
            return (
              <div key={key} className="setting-row">
                <span>{key}</span>
                <div className="setting-value">
                  <code title={shown}>{shown}</code>
                </div>
              </div>
            );
          })
        )}
      </div>
    </div>
  );
}
