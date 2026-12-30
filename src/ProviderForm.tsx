import { tr } from "./i18n";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { LoaderCircle } from "lucide-react";
import type { GatewayEdit } from "./bridge-contracts";
import { useBusyReport, useDirtyReport } from "./draft-report";
import EditBar from "./EditBar";
import type { SaveProvider } from "./gateway-edit";
import ProviderConnection from "./ProviderConnection";
import {
  formEdit,
  formFields,
  formProblem,
  offered,
  providerValues,
  takesCompacted,
  takesNew,
  type ChangeValues,
  type FormTab,
  type ProviderValues,
} from "./provider-draft";
import ProviderReliability from "./ProviderReliability";
import ProviderUses from "./ProviderUses";
import {
  errorOf,
  type ClientId,
  type GatewayAccounts,
  type Provider,
} from "./types";
import { useEdit, type Writing } from "./use-edit";

/** The dialog a provider is added in, which stays until it is answered. */
export type AddDialog = {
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
  accounts,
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
  /** What the instance offers to add as an account. */
  accounts?: GatewayAccounts;
  revision: string;
  disabled?: boolean;
  save: SaveProvider;
  dialog?: AddDialog;
}) {
  // One just added whose conversations were not saved with it: from here on
  // it is edited, and no second is added.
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
      return provider;
    };
    const receives = receivingDiffers(base, value);
    if (!item || fieldsDiffer(base, value)) {
      const provider = await send(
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
      if (!item && receives) setAdded(provider);
    }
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
      } catch (e) {
        const { code, message } = errorOf(e);
        throw { code, message: tr`接收范围未保存，其余设置已保存：${message}` };
      }
    dialog?.added(id);
  };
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
    (patch) =>
      edit.change((old) => ({
        ...old,
        ...(typeof patch === "function" ? patch(old) : patch),
      })),
    [edit.change],
  );
  useDirtyReport(edit.dirty, dialog?.onDirtyChange);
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
          accounts={accounts}
          revision={revision}
          fail={setError}
        />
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
              {failed ? tr`重试` : tr`保存`}
            </button>
          </div>
        </>
      ) : (
        <EditBar edit={edit} disabled={disabled} />
      )}
    </form>
  );
}
