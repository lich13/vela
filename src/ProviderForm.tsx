import { listOf, tr } from "./i18n";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { LoaderCircle } from "lucide-react";
import type { GatewayEdit } from "./bridge-contracts";
import { clientName } from "./ClientSelection";
import { useBusyReport, useDirtyReport } from "./draft-report";
import EditBar from "./EditBar";
import { gateways } from "./gateway-actions";
import { saveGatewayEdit, type SaveProvider } from "./gateway-edit";
import { useCommand } from "./pinned";
import PlatformChecks, {
  PlatformFailures,
  type PlatformFailure,
} from "./PlatformChecks";
import ProviderConnection from "./ProviderConnection";
import {
  alsoOn,
  formEdit,
  formFields,
  formProblem,
  offered,
  providerValues,
  takesCompacted,
  takesNew,
  valuesOn,
  type ChangeValues,
  type FormTab,
  type ProviderValues,
} from "./provider-draft";
import ProviderReliability from "./ProviderReliability";
import ProviderUses from "./ProviderUses";
import {
  errorOf,
  type ClientId,
  type Provider,
} from "./types";
import { useEdit, type Writing } from "./use-edit";

/** The dialog a provider is added in, which stays until it is answered. */
export type AddDialog = {
  /** The platforms the instance shows, of which others can be added to as well. */
  platforms: readonly ClientId[];
  notify: (text: string) => void;
  cancel: () => void;
  /** Everything is saved. */
  added: (id: string | undefined) => void;
  onDirtyChange: (dirty: boolean) => void;
  onBusyChange: (busy: boolean) => void;
};

/**
 * What a provider is reached by, used for and tried again by: one form over
 * three tabs, of which `tab` is shown. A new provider has no third.
 */
export default function ProviderForm({
  clientId,
  connectionMode,
  item: given,
  tab,
  onTab,
  revision,
  disabled = false,
  save,
  dialog,
}: {
  clientId: ClientId;
  connectionMode: "bearer" | "apiKey";
  /** The provider edited; none where one is added. */
  item?: Provider;
  tab: FormTab;
  /** Shows another of the form's tabs, for what is wrong in it. */
  onTab: (tab: FormTab) => void;
  revision: string;
  disabled?: boolean;
  save: SaveProvider;
  dialog?: AddDialog;
}) {
  // One just added with more of it still to be saved, the conversations it
  // takes or the other platforms: from here on it is edited, and no second is
  // added.
  const [added, setAdded] = useState<Provider>();
  const item = given ?? added;
  const saved = useMemo(
    () => providerValues(clientId, item),
    [clientId, item],
  );
  const { takeover } = offered(clientId, saved.protocol);
  const fieldsDiffer = (a: ProviderValues, b: ProviderValues) =>
    formFields(clientId, a) !== formFields(clientId, b);
  // pi's are among its form's own fields.
  const receivingDiffers = (a: ProviderValues, b: ProviderValues) =>
    takeover && a.receiving !== b.receiving;
  const command = useCommand();
  // The other platforms ticked, those of them it was added to, and those it
  // could not be.
  const [ticked, setTicked] = useState<readonly ClientId[]>([]);
  const [done, setDone] = useState<readonly ClientId[]>([]);
  const [failures, setFailures] = useState<PlatformFailure[]>([]);
  const others = (values: ProviderValues) =>
    dialog ? alsoOn(clientId, values, dialog.platforms) : [];
  // The keys it was last saved with and the address they were for, which the
  // form of a saved provider holds no more, for the platforms still to be
  // added to. The one its quota is asked with goes no further than its
  // address, as in the store.
  const typed = useRef<
    Pick<ProviderValues, "baseUrl" | "token" | "quotaAccessToken">
  >({ baseUrl: "", token: "" });
  const keysOf = ({ baseUrl, token, quotaAccessToken }: ProviderValues) => ({
    baseUrl,
    token: token || typed.current.token,
    quotaAccessToken:
      quotaAccessToken ??
      (baseUrl === typed.current.baseUrl
        ? typed.current.quotaAccessToken
        : undefined),
  });
  // The providers each of them had as this one, saved as it is, was first to
  // be added there: an answer may be lost and the provider not.
  const had = useRef<Partial<Record<ClientId, string[]>>>({});
  /** Adds it to each other platform ticked, and answers all it was added to. */
  const addElsewhere = async (value: ProviderValues, here?: Provider) => {
    const failed: PlatformFailure[] = [];
    const added = [...done];
    const filled = { ...value, ...typed.current };
    for (const id of others(value)) {
      if (!ticked.includes(id) || added.includes(id)) continue;
      try {
        const gateway = await command("get_gateway", { clientId: id });
        const before = (had.current[id] ??= gateway.providers.map((p) => p.id));
        const landed = gateway.providers.some(
          (p) =>
            !before.includes(p.id) &&
            p.name === here?.name &&
            p.baseUrl === here.baseUrl,
        );
        if (!landed)
          await saveGatewayEdit(
            id,
            gateway,
            formEdit(id, valuesOn(id, clientId, filled)),
            gateway.revision,
            gateways.entry(id).set,
            command,
          );
        added.push(id);
      } catch (e) {
        failed.push({ clientId: id, message: errorOf(e).message });
      }
    }
    setDone(added);
    setFailures(failed);
    return { added, complete: !failed.length };
  };
  /** Writes what changed, each against the revision the one before left. */
  const write = async ({
    value,
    base,
    revision,
    wrote,
  }: Writing<ProviderValues>) => {
    let id = item?.id;
    const send = async (edit: GatewayEdit, done?: string) => {
      const next = await save(edit, revision, done);
      if (!next) return;
      revision = next.revision;
      // A provider just added stands last.
      const provider = id
        ? next.providers.find((p) => p.id === id)
        : next.providers.at(-1);
      id = provider?.id;
      if (!given) setAdded(provider);
      return provider;
    };
    const receives = receivingDiffers(base, value);
    setFailures([]);
    let provider = item;
    if (!item || fieldsDiffer(base, value)) {
      provider = await send(
        formEdit(clientId, value, item),
        !item || receives ? undefined : tr`供应商已保存`,
      );
      // One added without a name goes by its host's from here on.
      if (!value.name.trim() && provider)
        value = { ...value, name: provider.name };
      wrote({
        value,
        base: { ...value, receiving: base.receiving },
        revision,
      });
      typed.current = keysOf(value);
      had.current = {};
    }
    const elsewhere = await addElsewhere(value, provider);
    if (receives && id)
      try {
        await send(
          {
            op: "takeoverProvider",
            id,
            handoffAfterCompaction: takesCompacted(value.receiving),
            takeNewThreads: takesNew(value.receiving),
          },
          item ? tr`供应商已保存` : undefined,
        );
        wrote({ value, base: value, revision });
      } catch (e) {
        const { code, message } = errorOf(e);
        throw { code, message: tr`接收范围未保存，其余设置已保存：${message}` };
      }
    // Each platform says itself why it could not be added to.
    if (!elsewhere.complete) throw { code: "PARTIAL", message: "" };
    if (elsewhere.added.length)
      dialog?.notify(tr`已添加到 ${named(elsewhere.added)}`);
    dialog?.added(id);
  };
  const named = (added: readonly ClientId[]) =>
    listOf([clientId, ...added].map(clientName));
  const form = useRef<HTMLFormElement>(null);
  // The rarer waits of endless mode, folded until one of them is wrong.
  const [moreWaits, setMoreWaits] = useState(false);
  const edit = useEdit({
    saved,
    revision,
    same: (a, b) => !fieldsDiffer(a, b) && !receivingDiffers(a, b),
    problem: (values) => {
      const problem = formProblem(clientId, values, item);
      if (!problem) return "";
      // What is wrong is said where it is typed.
      if (problem.tab === "reliability") setMoreWaits(true);
      onTab(problem.tab);
      return problem.message;
    },
    save: write,
    // After any other failure nothing was written, and a change made
    // elsewhere since is still a conflict.
    retryOver: "conflict",
    form,
    settled: !dialog,
  });
  const { value: values, busy, failed, error, setError } = edit;
  const change: ChangeValues = useCallback(
    (patch) => {
      setFailures([]);
      edit.change((old) => ({
        ...old,
        ...(typeof patch === "function" ? patch(old) : patch),
      }));
    },
    [edit.change],
  );
  const offeredTo = others(values);
  // Added here, it may still be waiting to be added elsewhere.
  const waiting =
    !!added && offeredTo.some((id) => ticked.includes(id) && !done.includes(id));
  useDirtyReport(edit.dirty || waiting, dialog?.onDirtyChange);
  useBusyReport(busy, dialog?.onBusyChange);
  // A field the browser finds wrong where it is not shown cannot be pointed
  // at: it is shown first, and the browser asked again.
  const asking = useRef(false);
  const showInvalid = (field: HTMLElement) => {
    // The first of them is the one the browser points at.
    const first = [...(form.current?.elements ?? [])].find(
      (e) => !(e as HTMLInputElement).validity?.valid,
    );
    if (field !== first) return false;
    const at = field.closest<HTMLElement>("[data-tab]")!.dataset.tab as FormTab;
    const folded = !!field.closest("details:not([open])");
    if (at === tab && !folded) return false;
    asking.current = true;
    onTab(at);
    if (folded) setMoreWaits(true);
    return true;
  };
  useEffect(() => {
    if (!asking.current) return;
    asking.current = false;
    form.current?.reportValidity();
  }, [tab, moreWaits]);
  const fields = { clientId, item, values, change, busy };
  return (
    <form
      ref={form}
      className="gateway-form provider-form"
      onSubmit={(e) => {
        e.preventDefault();
        void edit.submit();
      }}
      onInvalid={(e) => {
        if (showInvalid(e.target as HTMLElement)) e.preventDefault();
      }}
    >
      <section
        className="provider-section"
        data-tab="connection"
        hidden={tab !== "connection"}
      >
        <ProviderConnection
          key={edit.dropped}
          {...fields}
          connectionMode={connectionMode}
          revision={revision}
          fail={setError}
        />
        {dialog && offeredTo.length > 0 && (
          <div className="provider-platforms">
            <span>{tr`添加到的平台`}</span>
            <PlatformChecks
              platforms={dialog.platforms.filter(
                (id) => id === clientId || offeredTo.includes(id),
              )}
              checked={(id) => id === clientId || ticked.includes(id)}
              held={(id) => id === clientId || done.includes(id)}
              disabled={busy}
              toggle={(id, on) => {
                setError("");
                setFailures([]);
                setTicked((all) =>
                  on ? [...all, id] : all.filter((other) => other !== id),
                );
              }}
            />
          </div>
        )}
      </section>
      <section
        className="provider-section provider-uses"
        data-tab="uses"
        hidden={tab !== "uses"}
      >
        <ProviderUses {...fields} />
      </section>
      {given && (
        <section
          className="provider-section provider-reliability"
          data-tab="reliability"
          hidden={tab !== "reliability"}
        >
          <ProviderReliability
            {...fields}
            item={given}
            moreWaits={moreWaits}
            setMoreWaits={setMoreWaits}
          />
        </section>
      )}
      {dialog ? (
        <>
          {error && (
            <div className="banner error" role="alert">
              {error}
            </div>
          )}
          {failures.length > 0 && (
            <p className="muted confirmation-message" role="status">
              {tr`已添加到 ${named(done)}`}
            </p>
          )}
          <PlatformFailures failed={failures} />
          <div className="modal-actions">
            <button
              type="button"
              className="secondary"
              disabled={busy}
              onClick={dialog.cancel}
            >
              {tr`取消`}
            </button>
            <button className="primary" disabled={busy}>
              {busy && <LoaderCircle size={15} className="spin" />}
              {failed || failures.length ? tr`重试` : tr`保存`}
            </button>
          </div>
        </>
      ) : (
        <EditBar edit={edit} disabled={disabled} />
      )}
    </form>
  );
}
