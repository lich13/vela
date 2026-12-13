import { useMemo, useState, type ReactNode } from "react";
import type {
  AbilityMode,
  ClientId,
  GrokProtocol,
  Provider,
  ProviderAbility,
} from "./types";

type Listed = [ProviderAbility, string][];

const SEARCH: Listed = [["hosted_search", "内置搜索"]];

/** The special endpoints and hosted tools each client's requests may need of
 *  a provider, in the client's words. pi's depend on the node's protocol. */
const LISTED: Record<Exclude<ClientId, "pi">, Listed> = {
  codex: [
    ["alpha_search", "alpha search"],
    ["hosted_search", "内置搜索"],
    ["images", "图片"],
  ],
  claude: SEARCH,
  grok: [
    ["hosted_search", "内置搜索"],
    ["x_search", "X 搜索"],
  ],
  agy: [
    ["hosted_search", "内置搜索"],
    ["embeddings", "向量"],
    ["files", "文件"],
    ["cached_contents", "上下文缓存"],
  ],
  dsh: [
    ["tool_search", "搜索"],
    ["tool_fetch", "抓取"],
    ["tool_ocr", "OCR"],
    ["tool_asr", "语音识别"],
    ["tool_tts", "语音合成"],
    ["files", "文件"],
  ],
};

export const listedAbilities = (
  clientId: ClientId,
  protocol: GrokProtocol | null | undefined,
): Listed =>
  clientId === "pi"
    ? protocol === "chat_completions"
      ? []
      : SEARCH
    : LISTED[clientId];

const MODES: [AbilityMode, string][] = [
  ["auto", "自动"],
  ["on", "支持"],
  ["off", "不支持"],
];

const two = (n: number) => String(n).padStart(2, "0");
const clock = (at: number) => {
  const d = new Date(at);
  return `${two(d.getHours())}:${two(d.getMinutes())}`;
};

/** How the provider form sets what a provider serves beyond conversations.
 *  `element` is the folded “特殊接口” block, absent where the instance tells
 *  nothing of abilities or the client asks for none; `payload` goes with the
 *  saved form, every ability included, those not listed as they were. */
export function useProviderAbilities(
  clientId: ClientId,
  protocol: GrokProtocol | null | undefined,
  item: Provider | undefined,
  busy: boolean,
): {
  element: ReactNode;
  payload: { abilities?: Partial<Record<ProviderAbility, AbilityMode>> };
  snapshot: string;
} {
  const saved = item?.abilities;
  const [modes, setModes] = useState<
    Partial<Record<ProviderAbility, AbilityMode>>
  >(() =>
    Object.fromEntries(
      Object.entries(saved ?? {}).map(([ability, state]) => [
        ability,
        state?.mode ?? "auto",
      ]),
    ),
  );
  const listed = listedAbilities(clientId, protocol);
  // Read once: the hint says when a retry was due as the form opened.
  const now = useMemo(() => Date.now(), []);
  const payload = saved
    ? {
        abilities: Object.fromEntries(
          Object.entries(modes).filter(([, mode]) => mode && mode !== "auto"),
        ) as Partial<Record<ProviderAbility, AbilityMode>>,
      }
    : {};
  const element =
    saved && listed.length ? (
      <ProviderAbilities
        listed={listed}
        modes={modes}
        learned={(ability) => {
          const until = saved[ability]?.learnedUnsupportedUntil;
          return saved[ability]?.mode === "auto" &&
            (modes[ability] ?? "auto") === "auto" &&
            until &&
            until > now
            ? until
            : null;
        }}
        busy={busy}
        set={(ability, mode) =>
          setModes((old) => ({ ...old, [ability]: mode }))
        }
      />
    ) : null;
  return { element, payload, snapshot: JSON.stringify(payload) };
}

/** A row per listed ability: its name, the three modes, and below them, when
 *  an automatic provider was seen not to serve it, until when that holds. */
export default function ProviderAbilities({
  listed,
  modes,
  learned,
  busy,
  set,
}: {
  listed: Listed;
  modes: Partial<Record<ProviderAbility, AbilityMode>>;
  learned: (ability: ProviderAbility) => number | null;
  busy: boolean;
  set: (ability: ProviderAbility, mode: AbilityMode) => void;
}) {
  return (
    <details className="provider-abilities">
      <summary>特殊接口</summary>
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
                  自动检测：不支持，{clock(until)} 后重试
                </small>
              )}
            </div>
          );
        })}
      </div>
    </details>
  );
}
