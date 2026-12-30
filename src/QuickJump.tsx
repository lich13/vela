import { tr } from "./i18n";
import { useEffect, useId, useMemo, useRef, useState } from "react";
import { Network, Search, type LucideIcon } from "lucide-react";
import { clientName } from "./ClientSelection";
import type { Destination, Go, Named } from "./destination";
import { readGatewayDirectory } from "./gateway-directory";
import { useDialogFocus } from "./Modal";
import { errorOf, type ClientId } from "./types";
import { useWindowDialog } from "./window-dialogs";

/** As many as are worth looking through; a longer name finds the rest. */
const LISTED = 40;
type Place = {
  key: string;
  name: string;
  /** What it is of, searched along with its name. */
  of: string;
  icon?: LucideIcon;
  client?: ClientId;
  to: Destination;
};

/** Goes to a page, a platform or a provider by its name. */
export default function QuickJump({
  pages,
  clients,
  go,
  close,
}: {
  pages: readonly (readonly [
    Named,
    string,
    LucideIcon,
    /** Its shortcut. */
    string,
  ])[];
  /** The platforms the instance shown has on. */
  clients: readonly ClientId[];
  go: Go;
  close: () => void;
}) {
  const frame = useDialogFocus({ onClose: close });
  useWindowDialog(close);
  const list = useId();
  const [query, setQuery] = useState("");
  const [at, setAt] = useState(0);
  const [providers, setProviders] = useState<Place[]>([]);
  const [error, setError] = useState("");
  useEffect(() => {
    let gone = false;
    readGatewayDirectory()
      .then((directory) => {
        if (gone) return;
        setProviders(
          directory.flatMap(({ clientId, providers }) =>
            providers.map((p) => ({
              key: `${clientId}:${p.id}`,
              name: p.name,
              of: clientName(clientId),
              client: clientId,
              to: {
                page: "gateway",
                clientId,
                provider: { id: p.id },
              },
            })),
          ),
        );
      })
      .catch((e) => {
        if (!gone) setError(errorOf(e).message);
      });
    return () => {
      gone = true;
    };
  }, []);
  const shown = useMemo(() => {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    const places: Place[] = [
      ...pages.map(([page, name, icon, key]) => ({
        key: page,
        name,
        of: key,
        icon,
        to: { page },
      })),
      ...clients.map((clientId) => ({
        key: clientId,
        name: clientName(clientId),
        of: tr`网关`,
        icon: Network,
        client: clientId,
        to: { page: "gateway" as const, clientId },
      })),
      // There may be many: they come once something is looked for.
      ...(words.length
        ? providers.filter((p) => p.client && clients.includes(p.client))
        : []),
    ];
    return places
      .filter((place) => {
        const text = `${place.name} ${place.of}`.toLowerCase();
        return words.every((word) => text.includes(word));
      })
      .slice(0, LISTED);
  }, [query, pages, clients, providers]);
  // The list may have become shorter under the one marked.
  const marked = Math.min(at, shown.length - 1);
  const row = useRef<HTMLLIElement>(null);
  useEffect(() => {
    row.current?.scrollIntoView?.({ block: "nearest" });
  }, [marked]);
  const pick = (place: Place | undefined) => {
    if (!place) return;
    close();
    go(place.to);
  };
  return (
    <dialog
      {...frame.dialog}
      {...frame.backdrop}
      className="modal quick-jump"
      aria-label={tr`快速跳转`}
    >
      <div className="quick-jump-field">
        <Search size={16} aria-hidden="true" />
        <input
          data-dialog-heading
          role="combobox"
          aria-label={tr`跳转到`}
          aria-expanded="true"
          aria-controls={list}
          aria-activedescendant={
            shown[marked] ? `${list}-${marked}` : undefined
          }
          placeholder={tr`跳转到页面、平台或供应商`}
          autoComplete="off"
          spellCheck={false}
          value={query}
          onChange={(e) => {
            setQuery(e.target.value);
            setAt(0);
          }}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing || e.keyCode === 229) return;
            if (e.key === "Enter") pick(shown[marked]);
            else if (e.key === "ArrowDown")
              setAt((marked + 1) % Math.max(1, shown.length));
            else if (e.key === "ArrowUp")
              setAt((marked + shown.length - 1) % Math.max(1, shown.length));
            else return;
            e.preventDefault();
          }}
        />
      </div>
      <ul id={list} role="listbox" aria-label={tr`跳转目标`}>
        {shown.map((place, index) => {
          const Icon = place.icon;
          return (
            <li
              key={place.key}
              id={`${list}-${index}`}
              ref={index === marked ? row : undefined}
              role="option"
              aria-selected={index === marked}
              data-client={place.client}
              onMouseMove={() => setAt(index)}
              onClick={() => pick(place)}
            >
              {place.client ? (
                <span className="dot" />
              ) : (
                Icon && <Icon size={15} />
              )}
              <span>{place.name}</span>
              <small>{place.of}</small>
            </li>
          );
        })}
        {!shown.length && <li className="muted">{tr`没有匹配的结果`}</li>}
      </ul>
      {error && (
        <p className="form-error" role="alert">
          {tr`供应商读取失败：${error}`}
        </p>
      )}
    </dialog>
  );
}
