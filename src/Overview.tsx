import type { Page } from "./App";
import PageBar from "./PageBar";
import Skeleton from "./Skeleton";
import type { ClientId } from "./types";

/** The page the window opens on: every platform at a glance, and its switches. */
export default function Overview({
  enabledClients,
}: {
  enabledClients: readonly ClientId[];
  notify: (message: string) => void;
  setError: (message: string) => void;
  open: (page: Page) => void;
}) {
  return (
    <section className="page">
      <PageBar title="总览" />
      <div className="page-body">
        <Skeleton rows={enabledClients.length} />
      </div>
    </section>
  );
}
