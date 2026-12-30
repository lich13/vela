import { tr } from "./i18n";
import { useMemo } from "react";
import type {
  AbilityMode,
  ClientId,
  GrokProtocol,
  Provider,
  ProviderAbility,
} from "./types";

type Listed = [ProviderAbility, string][];

const SEARCH: Listed = [["hosted_search", tr`内置搜索`]];

/** The special endpoints and hosted tools each client's requests may need of
 *  a provider, in the client's words. pi's depend on the node's protocol. */
const LISTED: Record<Exclude<ClientId, "pi">, Listed> = {
  codex: [
    ["alpha_search", "alpha search"],
    ["hosted_search", tr`内置搜索`],
    ["images", tr`图片`],
  ],
  claude: SEARCH,
  grok: [
    ["hosted_search", tr`内置搜索`],
    ["x_search", tr`X 搜索`],
  ],
  agy: [
    ["hosted_search", tr`内置搜索`],
    ["embeddings", tr`向量`],
    ["files", tr`文件`],
    ["cached_contents", tr`上下文缓存`],
  ],
  dsh: [
    ["tool_search", tr`搜索`],
    ["tool_fetch", tr`抓取`],
    ["tool_ocr", "OCR"],
    ["tool_asr", tr`语音识别`],
    ["tool_tts", tr`语音合成`],
    ["files", tr`文件`],
  ],
};

const listedAbilities = (
  clientId: ClientId,
  protocol: GrokProtocol,
): Listed =>
  clientId === "pi"
    ? protocol === "chat_completions"
      ? []
      : SEARCH
    : LISTED[clientId];

const MODES: [AbilityMode, string][] = [
  ["auto", tr`自动`],
  ["on", tr`支持`],
  ["off", tr`不支持`],
];

const two = (n: number) => String(n).padStart(2, "0");
const clock = (at: number) => {
  const d = new Date(at);
  return `${two(d.getHours())}:${two(d.getMinutes())}`;
};

/** The folded “特殊接口” block: a row per ability the client asks for, with its
 *  name, the three modes, and below them, when an automatic provider was seen
 *  not to serve it, until when that holds. Nothing where the client asks for
 *  none. */
export default function ProviderAbilities({
  clientId,
  protocol,
  saved,
  modes,
  busy,
  set,
}: {
  clientId: ClientId;
  protocol: GrokProtocol;
  saved: NonNullable<Provider["abilities"]>;
  modes: Partial<Record<ProviderAbility, AbilityMode>>;
  busy: boolean;
  set: (ability: ProviderAbility, mode: AbilityMode) => void;
}) {
  // Read once: the hint says when a retry was due as the form opened.
  const now = useMemo(() => Date.now(), []);
  const listed = listedAbilities(clientId, protocol);
  if (!listed.length) return null;
  const learned = (ability: ProviderAbility) => {
    const state = saved[ability];
    const until = state?.learnedUnsupportedUntil;
    return state?.mode === "auto" &&
      (modes[ability] ?? "auto") === "auto" &&
      until &&
      until > now
      ? until
      : null;
  };
  return (
    <details className="provider-abilities">
      <summary>{tr`特殊接口`}</summary>
      <div className="provider-ability-list">
        {listed.map(([ability, label]) => {
          const until = learned(ability);
          return (
            <div className="provider-ability" key={ability}>
              <span>{label}</span>
              <div className="segmented" role="group" aria-label={label}>
                {MODES.map(([mode, text]) => (
                  <button
                    key={mode}
                    type="button"
                    aria-pressed={(modes[ability] ?? "auto") === mode}
                    disabled={busy}
                    onClick={() => set(ability, mode)}
                  >
                    {text}
                  </button>
                ))}
              </div>
              {until && (
                <small className="muted">
                  {tr`自动检测：不支持，${clock(until)} 后重试`}
                </small>
              )}
            </div>
          );
        })}
      </div>
    </details>
  );
}
