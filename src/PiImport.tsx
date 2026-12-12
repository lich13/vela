import { useEffect, useState } from "react";
import { command } from "./bridge";
import type { PiImportItem, PiImportPreview } from "./bridge-contracts";
import { quickClientName } from "./ClientSelection";
import { protocolNames } from "./client-protocols";
import { errorOf } from "./types";

const statuses: Record<PiImportItem["status"], string> = {
  ready: "可导入",
  imported: "已导入",
  needsKey: "需填写密钥",
  unsupported: "不支持",
};

/**
 * What can be brought into pi's gateway: the other platforms' providers and
 * pi's own, as `preview_pi_import` finds them. It lists them and no more;
 * choosing, typing keys and `commit_pi_import` come with the import work, and
 * nothing opens this yet.
 */
export default function PiImport() {
  const [preview, setPreview] = useState<PiImportPreview | null>(null);
  const [error, setError] = useState("");
  useEffect(() => {
    let gone = false;
    let token: string | null = null;
    void command("preview_pi_import")
      .then((next) => {
        token = next.token;
        // Read after the list was left: nothing holds the preview any more.
        if (gone) {
          if (token) void command("cancel_pi_import", { token }).catch(() => {});
          return;
        }
        setPreview(next);
        setError(next.error ?? "");
      })
      .catch((e) => {
        if (!gone) setError(errorOf(e).message);
      });
    return () => {
      gone = true;
      if (token) void command("cancel_pi_import", { token }).catch(() => {});
    };
  }, []);
  if (error)
    return (
      <p className="form-error" role="alert">
        {error}
      </p>
    );
  if (!preview) return <div className="empty">正在读取可导入的供应商…</div>;
  if (!preview.items.length)
    return <div className="empty">没有可导入的供应商</div>;
  return (
    <ul className="dsh-results" aria-label="可导入的供应商">
      {preview.items.map((item) => (
        <li key={item.id}>
          <span>
            {quickClientName(item.source)} · {item.name}
          </span>
          <span className="muted">
            {protocolNames[item.protocol]} · {statuses[item.status]}
          </span>
          {item.reason && <span className="muted">{item.reason}</span>}
        </li>
      ))}
    </ul>
  );
}
