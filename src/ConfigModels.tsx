import { said, tr } from "./i18n";
import { useState } from "react";
import { RefreshCw } from "lucide-react";
import { command } from "./bridge";
import { clientName } from "./ClientSelection";
import { modelList } from "./config-controls";
import { live } from "./live";
import { useCommand } from "./pinned";
import { useTransientError } from "./transient-error";
import { errorOf, type ClientId } from "./types";

/** The models each client's gateway lists: what the client may ask for. */
const listed = live<ClientId, string[]>({
  read: async (clientId) =>
    (await command("get_gateway_models", { clientId })).models.map(
      (model) => model.id,
    ),
  watch: () => ({}),
});

/**
 * What the fields of a configuration that take a model suggest: `aliases` and
 * the models the client's gateway lists. Those of the provider chosen, which
 * need not be among them, are read when asked for.
 */
export default function ConfigModels({
  clientId,
  aliases = [],
  readable = true,
}: {
  clientId: ClientId;
  aliases?: string[];
  /** Whether what is shown is where to ask for them. */
  readable?: boolean;
}) {
  const command = useCommand();
  // Suggestions only: a model stays typeable where they cannot be read.
  const { value: models = [], set } = listed.use(clientId);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useTransientError();
  const read = async () => {
    setLoading(true);
    setError("");
    try {
      const gateway = await command("get_gateway", { clientId });
      const providerId = gateway.selected ?? gateway.providers[0]?.id;
      if (!providerId)
        throw new Error(tr`请先添加 ${clientName(clientId)} 供应商`);
      const list = await command("list_provider_models", {
        clientId,
        providerId,
        force: true,
      });
      if (list.error) setError(said(list.error));
      // One that is stale was read over another connection than it has now.
      if (!list.stale) set([...new Set([...models, ...list.models])]);
    } catch (e) {
      setError(errorOf(e).message);
    } finally {
      setLoading(false);
    }
  };
  return (
    <>
      <datalist id={modelList}>
        {[...new Set([...aliases, ...models])].map((model) => (
          <option key={model} value={model} />
        ))}
      </datalist>
      {readable && error && (
        <p className="inline-error" role="alert">
          {error}
        </p>
      )}
      {readable && (
        <button
          type="button"
          className="text-button"
          disabled={loading}
          onClick={() => void read()}
        >
          <RefreshCw size={14} className={loading ? "spin" : ""} />
          {tr`读取模型`}
        </button>
      )}
    </>
  );
}
