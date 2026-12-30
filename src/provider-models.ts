import { said } from "./i18n";
import { useEffect, useRef, useState } from "react";
import { command } from "./bridge";
import { errorOf, type ClientId, type ModelCatalog } from "./types";

/**
 * A provider's own model list. It is read when the provider, or the `version`
 * given, changes, and again on `load`; an earlier read's answer never replaces
 * a later one's.
 */
export function useProviderModels(
  clientId: ClientId,
  providerId: string,
  version?: string,
) {
  const [catalog, setCatalog] = useState<ModelCatalog | null>(null);
  const [loading, setLoading] = useState(false);
  // What the last read failed with; it stays until a read succeeds.
  const [failure, setFailure] = useState("");
  const generation = useRef(0);
  const load = async (force: boolean) => {
    const current = ++generation.current;
    setLoading(true);
    try {
      const result = await command("list_provider_models", {
        clientId,
        providerId,
        force,
      });
      if (current === generation.current) {
        setCatalog(result);
        setFailure("");
      }
    } catch (e) {
      if (current === generation.current) setFailure(errorOf(e).message);
    } finally {
      if (current === generation.current) setLoading(false);
    }
  };
  useEffect(() => {
    setCatalog(null);
    void load(false);
    return () => {
      generation.current++;
    };
  }, [clientId, providerId, version]);
  return {
    catalog,
    models: catalog?.models ?? [],
    loading,
    /** The failed read, or what the list itself reports. */
    error: failure || (said(catalog?.error) ?? ""),
    load,
  };
}
