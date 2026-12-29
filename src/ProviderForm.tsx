import { useCallback, useEffect, useRef, useState } from "react";
import { LoaderCircle } from "lucide-react";
import type { GatewayEdit } from "./bridge-contracts";
import { useBusyReport, useDirtyReport } from "./draft-report";
import type { EditRevision } from "./gateway-edit";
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
import { useTransientError } from "./transient-error";
import {
  errorOf,
  type ClientId,
  type GatewayAccounts,
  type GatewayState,
  type Provider,
} from "./types";

/**
 * What a provider is reached by, used for and tried again by: one form over
 * three tabs, of which `tab` is shown. A new provider has no third.
 */
export default function ProviderForm({
  clientId,
  connectionMode,
  item,
  tab,
  onTab,
  accounts,
  revision,
  saved,
  close,
  cancel,
  save,
  onDirtyChange,
  onBusyChange,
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
  /** Takes the provider as a write of this form left it. */
  saved: (provider: Provider) => void;
  /** Closes the dialog once everything is saved. */
  close: () => void;
  cancel: () => void;
  revision: string;
  save: (
    p: GatewayEdit,
    revision: EditRevision,
  ) => Promise<GatewayState | undefined>;
  onDirtyChange?: (dirty: boolean) => void;
  onBusyChange: (busy: boolean) => void;
}) {
  const baseline = useRef<EditRevision>(revision);
  const [busy, setBusy] = useState(false),
    [error, setError] = useTransientError();
  useBusyReport(busy, onBusyChange);
  // A save failed: the button says so, and saves again.
  const [failed, setFailed] = useState(false);
  const [values, setValues] = useState(() => providerValues(clientId, item));
  const change: ChangeValues = useCallback(
    (patch) =>
      setValues((old) => ({
        ...old,
        ...(typeof patch === "function" ? patch(old) : patch),
      })),
    [],
  );
  const draftOf = (values: ProviderValues) =>
    JSON.stringify([
      formFields(clientId, values),
      values.receiving,
      values.maxConcurrency,
      values.maxRpm,
    ]);
  const draft = draftOf(values);
  const initialDraft = useRef(draft);
  useDirtyReport(draft !== initialDraft.current, onDirtyChange);
  const form = useRef<HTMLFormElement>(null);
  // The rarer waits of endless mode, folded until one of them is wrong.
  const [moreWaits, setMoreWaits] = useState(false);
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
  // What was written so far, or stood as the form opened: a save that fails
  // on the way leaves the rest alone for the next.
  const written = useRef({
    fields: null as string | null,
    receiving: values.receiving,
    maxConcurrency: Number(values.maxConcurrency),
    maxRpm: Number(values.maxRpm),
  });
  /** Writes what changed, each against the revision the one before left. */
  const write = async (payload: GatewayEdit) => {
    const done = written.current;
    let id = item?.id;
    let step = "";
    const send = async (edit: GatewayEdit) => {
      const next = await save(edit, baseline.current);
      if (!next) return;
      baseline.current = next.revision;
      // A provider just added stands last.
      const provider = id
        ? next.providers.find((p) => p.id === id)
        : next.providers.at(-1);
      if (!provider) return;
      id = provider.id;
      saved(provider);
      return provider;
    };
    const { receiving } = values,
      maxConcurrency = Number(values.maxConcurrency),
      maxRpm = Number(values.maxRpm);
    try {
      if (done.fields !== formFields(clientId, values)) {
        const provider = await send(payload);
        // One added without a name goes by its host's from here on.
        const name = values.name.trim()
          ? values.name
          : (provider?.name ?? values.name);
        change({ name });
        done.fields = formFields(clientId, { ...values, name });
      }
      // pi's are among its form's own fields.
      if (
        offered(clientId, values.protocol).takeover &&
        receiving !== done.receiving &&
        id
      ) {
        step = "接收范围";
        await send({
          op: "takeoverProvider",
          id,
          handoffAfterCompaction: takesCompacted(receiving),
          takeNewThreads: takesNew(receiving),
        });
        done.receiving = receiving;
      }
      if (maxConcurrency !== done.maxConcurrency && id) {
        step = "并发上限";
        await send({ op: "concurrencyProvider", id, maxConcurrency });
        done.maxConcurrency = maxConcurrency;
      }
      if (maxRpm !== done.maxRpm && id) {
        step = "RPM 上限";
        await send({ op: "rpmProvider", id, maxRpm });
        done.maxRpm = maxRpm;
      }
    } catch (e) {
      const { code, message } = errorOf(e);
      // Told of the conflict, a retry writes over what is there by then.
      // After any other failure nothing was written, and a change made
      // elsewhere since is still a conflict.
      if (code === "CONFLICT") baseline.current = null;
      setFailed(true);
      setError(
        step ? `${step}未保存，其余设置已保存：${message}` : message,
      );
      return;
    }
    close();
  };
  const submit = () => {
    const problem = formProblem(clientId, values, item);
    if (problem) {
      // What is wrong is said where it is typed.
      if (problem.tab === "reliability") setMoreWaits(true);
      onTab(problem.tab);
      setError(problem.message);
      return;
    }
    setError("");
    setBusy(true);
    void write(formEdit(clientId, values, item)).finally(() => setBusy(false));
  };
  const fields = { clientId, item, values, change, busy };
  return (
    <form
      ref={form}
      className="gateway-form provider-form"
      onSubmit={(e) => {
        e.preventDefault();
        submit();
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
      {item && (
        <section
          className="provider-section provider-reliability"
          data-tab="reliability"
          hidden={tab !== "reliability"}
        >
          <ProviderReliability
            {...fields}
            item={item}
            moreWaits={moreWaits}
            setMoreWaits={setMoreWaits}
          />
        </section>
      )}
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
          onClick={cancel}
        >
          取消
        </button>
        <button className="primary" disabled={busy}>
          {busy && <LoaderCircle size={15} className="spin" />}
          {failed ? "重试" : "保存"}
        </button>
      </div>
    </form>
  );
}
