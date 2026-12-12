import { useCallback, useEffect, useRef, useState } from "react";
import { RotateCcw } from "lucide-react";
import { command } from "./bridge";
import type { PiFileKey, PiFileView } from "./bridge-contracts";
import ClientSelection from "./ClientSelection";
import { configClients } from "./config-fields";
import { useCodeMirrorSurface } from "./codeMirrorLoader";
import PiModels from "./PiModels";
import PiSettings from "./PiSettings";
import { subscriptions } from "./subscriptions";
import { errorOf, type ConfigClientId } from "./types";

const files: PiFileKey[] = ["settings", "models", "auth"];
const names: Record<PiFileKey, string> = {
  settings: "settings.json",
  models: "models.json",
  auth: "auth.json",
};
const noop = () => {};
const valid = async () => {};

/**
 * pi's three files. Read only so far: each is shown as its JSON, and
 * settings.json and models.json also as a summary. Saving, restoring and the
 * forms come with the configuration work, which is what `onDirty` and
 * `onMessage` are taken for.
 */
export default function PiConfigEditor({
  select,
  visibleClients = configClients,
  theme,
}: {
  select: (id: ConfigClientId) => void;
  /** The switcher's platforms; every one where it is not said. */
  visibleClients?: readonly ConfigClientId[];
  theme: "light" | "dark";
  onDirty: (dirty: boolean) => void;
  onMessage: (message: string) => void;
}) {
  const [key, setKey] = useState<PiFileKey>("settings");
  const [doc, setDoc] = useState<PiFileView | null>(null);
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(false);
  const [visual, setVisual] = useState(false);
  const sequence = useRef(0);
  const handleEditorLoadError = useCallback(
    (e: unknown) => setError(errorOf(e).message),
    [],
  );
  // auth.json is a masked summary with no form of its own.
  const dual = key !== "auth";
  const Surface = useCodeMirrorSurface(
    !!doc && (!dual || !visual),
    handleEditorLoadError,
  );
  const load = useCallback(async (file: PiFileKey) => {
    const id = ++sequence.current;
    setLoading(true);
    setError("");
    try {
      const next = await command("read_pi_file", { key: file });
      if (id === sequence.current) setDoc(next);
    } catch (e) {
      if (id === sequence.current) {
        // Without a document there is nothing else to show, so this stays.
        setError(errorOf(e).message);
        setDoc(null);
      }
    } finally {
      if (id === sequence.current) setLoading(false);
    }
  }, []);
  useEffect(() => {
    void load(key);
    return () => {
      sequence.current++;
    };
  }, [key, load]);
  // Nothing here is a draft, so a file changed outside is simply read again.
  const keyRef = useRef(key);
  keyRef.current = key;
  useEffect(() => {
    const events = subscriptions((e) => setError(errorOf(e).message));
    events.watch("config-state", (s) => {
      if (s.clientId === "pi") void load(keyRef.current);
    });
    return () => events.dispose();
  }, [load]);
  return (
    <section className="config-page dsh-config-page pi-config-page">
      <div className="config-heading">
        <ClientSelection
          visibleClients={visibleClients}
          client="pi"
          select={select}
          disabled={loading}
        />
        {dual && (
          <div className="segmented" aria-label="编辑方式">
            <button
              aria-pressed={visual}
              disabled={loading}
              onClick={() => setVisual(true)}
            >
              可视化
            </button>
            <button
              aria-pressed={!visual}
              disabled={loading}
              onClick={() => setVisual(false)}
            >
              JSON
            </button>
          </div>
        )}
      </div>
      <div className="editor-toolbar">
        <div className="dsh-file-selectors">
          <label>
            文件
            <select
              aria-label="pi 配置文件"
              value={key}
              disabled={loading}
              onChange={(e) => {
                setDoc(null);
                setKey(e.target.value as PiFileKey);
              }}
            >
              {files.map((file) => (
                <option key={file} value={file}>
                  {names[file]}
                </option>
              ))}
            </select>
          </label>
        </div>
        <span>
          {names[key]}
          {doc?.readOnly && " · 只读"}
        </span>
        <div className="inline dsh-editor-actions">
          <button disabled={loading} onClick={() => void load(key)}>
            <RotateCcw size={14} />
            重新读取
          </button>
        </div>
      </div>
      {error && (
        <p className="banner error" role="alert">
          {error}
        </p>
      )}
      <div className="dsh-source-editor">
        {!doc ? (
          !error && <div className="empty">正在读取配置…</div>
        ) : dual && visual ? (
          key === "models" ? (
            <PiModels doc={doc} />
          ) : (
            <PiSettings doc={doc} />
          )
        ) : Surface ? (
          <Surface
            mode="json"
            ariaLabel="pi 配置内容"
            value={doc.text}
            theme={theme}
            editable={false}
            // The file's secrets come masked already.
            maskSecrets={false}
            onSave={noop}
            validateText={valid}
            onChange={noop}
          />
        ) : (
          <div className="empty">正在加载编辑器…</div>
        )}
      </div>
    </section>
  );
}
