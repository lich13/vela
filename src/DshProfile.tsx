import { clauses, said, tr } from "./i18n";
import { useEffect, useState } from "react";
import { command } from "./bridge";
import type { DshDeepSeekKey, DshPreview } from "./bridge-contracts";
import { useInstance } from "./instance";
import { errorOf, type GatewayState } from "./types";
import { pinned } from "./pinned";
import { useTransientError } from "./transient-error";
import { useWindowDialog } from "./window-dialogs";
import Modal from "./Modal";
import { useDshCatalog } from "./dsh-catalog";
import DshRoutes from "./DshRoutes";
import { preferredDshProfile, rememberDshProfile } from "./dsh-profile";

/**
 * Attaches every profile. With `keepChosen`, a profile the user sent elsewhere
 * in DSH stays where it is: the page's one-click sync asks for that, and the
 * dialog's own confirmation takes every profile back. With `addOfficialKey`,
 * DSH's own DeepSeek key joins the queue in the same change.
 */
export async function connectDsh(
  state: GatewayState,
  preview: DshPreview,
  {
    changeModel = false,
    keepChosen = false,
    addOfficialKey = false,
  }: {
    changeModel?: boolean;
    keepChosen?: boolean;
    addOfficialKey?: boolean;
  } = {},
  command = pinned(),
) {
  if (!preview.profile) throw new Error(tr`没有可用的 DSH profile`);
  const result = await command("attach_dsh_profiles", {
    all: true,
    options: {
      profile: preview.profile,
      protocol: "chat_completions",
      model: !preview.attached || changeModel ? preview.model : null,
      makeDefault: true,
    },
    expectedRevision: state.revision,
    previewRevision: preview.revision,
    ...(keepChosen ? { keepChosen: true } : {}),
    ...(addOfficialKey ? { addOfficialKey: true } : {}),
  });
  const failed = result.results.filter((item) => item.status !== "success");
  if (failed.length)
    throw new Error(
      clauses(
        failed.map(
          (item) => tr`${item.profile}：${said(item.error) || tr`未执行`}`,
        ),
      ),
    );
  if (!state.running && result.state.mode !== "auto") {
    result.state = await command("update_gateway", {
      clientId: "dsh",
      expectedRevision: result.state.revision,
      edit: { op: "mode", mode: "auto" },
    });
  }
  return result.state;
}

export default function DshProfile({
  state,
  close,
  update,
  notify,
}: {
  state: GatewayState;
  close: () => void;
  update: (state: GatewayState) => void;
  notify: (text: string) => void;
}) {
  const catalog = useDshCatalog();
  const [changeModel, setChangeModel] = useState(false);
  // The profile asked for. The one read in its place is the preview's.
  const [profile, setProfile] = useState(preferredDshProfile);
  const [preview, setPreview] = useState<DshPreview | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useTransientError();
  useWindowDialog(close, busy);
  // Without a preview the form cannot go on, so its failure stays until
  // another profile is read.
  const [previewError, setPreviewError] = useState("");
  // DSH's own key can join the queue as DSH is taken over, never by a sync.
  const { supports } = useInstance();
  const keyOffered = !state.running && supports("get_dsh_deepseek_key");
  const [key, setKey] = useState<DshDeepSeekKey | null>(null);
  // Until it is decided by hand: where nothing else would answer. Taking DSH
  // over turns the automatic mode on, so the queue alone tells.
  const [addKey, setAddKey] = useState<boolean | null>(null);
  const alone =
    !!preview &&
    !preview.providers?.some((p) => !p.error) &&
    !state.providers.some((p) => p.queued && !p.specialOnly);
  const adding = !!key?.available && (addKey ?? alone);
  useEffect(() => {
    if (!keyOffered) return;
    let gone = false;
    void command("get_dsh_deepseek_key")
      .then((next) => {
        if (!gone) setKey(next);
      })
      .catch((e) => {
        if (!gone) setError(errorOf(e).message);
      });
    return () => {
      gone = true;
    };
  }, [keyOffered]);
  useEffect(() => {
    let gone = false;
    setPreview(null);
    setChangeModel(false);
    setError("");
    setPreviewError("");
    void command("preview_dsh_profile", {
      profile,
    })
      .then((next) => {
        if (!gone) setPreview(next);
      })
      .catch((e) => {
        if (!gone) setPreviewError(errorOf(e).message);
      });
    return () => {
      gone = true;
    };
  }, [profile]);
  return (
    <Modal
      title={state.running ? tr`同步 DSH` : tr`导入并接入 DSH`}
      close={close}
      busy={busy}
      compact
    >
      <form
        className="gateway-form"
        onSubmit={(e) => {
          e.preventDefault();
          if (!preview) return;
          setBusy(true);
          setError("");
          void connectDsh(state, preview, {
            changeModel,
            addOfficialKey: adding,
          })
            .then((next) => {
              update(next);
              notify(
                state.running ? tr`DSH 已同步` : tr`DSH 已接入，自动切换已启用`,
              );
              close();
            })
            .catch((e) => setError(errorOf(e).message))
            .finally(() => setBusy(false));
        }}
      >
        <label>
          {tr`配置来源`}
          <select
            aria-label={tr`DSH 配置来源`}
            value={preview?.profile || profile}
            disabled={busy}
            onChange={(e) => {
              rememberDshProfile(e.target.value);
              setProfile(e.target.value);
            }}
          >
            {preview?.profiles.map((p) => (
              <option key={p}>{p}</option>
            ))}
          </select>
        </label>
        <label>
          {tr`新会话默认模型`}
          <select
            value={preview?.model ?? ""}
            aria-label={tr`新会话默认模型`}
            disabled={!preview || busy}
            onChange={(e) => {
              setChangeModel(true);
              setPreview((p) => p && { ...p, model: e.target.value });
            }}
          >
            {[
              ...new Set(
                [preview?.model, ...catalog.models.map((m) => m.id)].filter(
                  (id): id is string => !!id,
                ),
              ),
            ].map((id) => (
              <option key={id} value={id}>
                {catalog.models.find((m) => m.id === id)?.name ?? id}
              </option>
            ))}
          </select>
        </label>
        <button
          type="button"
          className="text-button"
          disabled={busy || catalog.loading}
          onClick={() => void catalog.refresh()}
        >
          {tr`刷新官方模型`}
        </button>
        {catalog.error && (
          <p className="form-error" role="alert">
            {catalog.error}
          </p>
        )}
        <DshRoutes routes={preview?.states} />
        {!!preview?.providers?.length && (
          <ul className="dsh-results">
            {preview.providers
              .filter(
                (p, i, all) =>
                  all.findIndex(
                    (v) => v.name === p.name && v.error === p.error,
                  ) === i,
              )
              .map((p) => (
                <li key={`${p.profile}:${p.name}`}>
                  <strong>{p.name}</strong>
                  {p.error && (
                    <span className="form-error">{said(p.error)}</span>
                  )}
                </li>
              ))}
          </ul>
        )}
        {key?.available ? (
          <div>
            <label className="provider-option">
              <input
                type="checkbox"
                checked={adding}
                disabled={busy || !preview}
                onChange={(e) => setAddKey(e.target.checked)}
              />
              {tr`加入 DSH 的官方 Key（…${key.masked}）`}
            </label>
            <small className="muted">
              {tr`添加为自动队列里的普通供应商，DSH 换 Key 后自动跟随`}
            </small>
          </div>
        ) : (
          key &&
          alone && (
            <p className="muted confirmation-message">
              {tr`${said(key.message) ?? tr`DSH 当前没有可用的 Key`}。没有可导入的供应商，接入后需先添加一个才能对话。`}
            </p>
          )
        )}
        {(error || previewError) && (
          <p className="banner error" role="alert">
            {error || previewError}
          </p>
        )}
        <footer className="modal-actions">
          <button type="button" className="secondary" disabled={busy} onClick={close}>
            {tr`取消`}
          </button>
          <button className="primary" disabled={busy || !preview?.profile}>
            {state.running ? tr`同步` : tr`导入并接入`}
          </button>
        </footer>
      </form>
    </Modal>
  );
}
