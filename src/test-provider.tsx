import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createRef, useState } from "react";
import { expect } from "vitest";
import type { GatewayEdit } from "./bridge-contracts";
import type { EditRevision, SaveProvider } from "./gateway-edit";
import GatewayProviderDialog from "./GatewayProviderDialog";
import ProviderPane, { type ProviderTab } from "./GatewayProviderPane";
import type {
  ClientId,
  GatewayState,
  Provider,
} from "./types";

type Shown = {
  clientId: ClientId;
  /** The provider set; none where one is added. */
  item?: Provider;
  tab?: ProviderTab;
  connectionMode?: "bearer" | "apiKey";
  revision?: string;
  save?: (edit: GatewayEdit, revision: EditRevision) => unknown;
  notify?: (text: string) => void;
  update?: (state: GatewayState) => void;
  added?: (id: string | undefined) => void;
  /** The platforms the instance shows, where one is added; its own alone otherwise. */
  platforms?: readonly ClientId[];
};

/** As the page saves: what is told once it is done is left to `notify`. */
const saving =
  ({ save, notify }: Pick<Shown, "save" | "notify">): SaveProvider =>
  async (edit, revision, done) => {
    const state = await save?.(edit, revision);
    if (done) notify?.(done);
    return state as GatewayState | undefined;
  };

function Pane({
  clientId,
  item,
  tab: first = "connection",
  connectionMode = "bearer",
  revision = "fixture-revision",
  update = () => {},
  ...props
}: Shown & { item: Provider }) {
  const [tab, setTab] = useState(first);
  const [heading] = useState(() => createRef<HTMLHeadingElement>());
  return (
    <ProviderPane
      clientId={clientId}
      provider={item}
      mode="manual"
      chosen={false}
      connectionMode={connectionMode}
      revision={revision}
      status=""
      quota={undefined}
      gone={false}
      disabled={false}
      first
      last
      elsewhere={[]}
      naming={null}
      tab={tab}
      onTab={setTab}
      heading={heading}
      back={() => {}}
      dismiss={() => {}}
      act={() => {}}
      save={saving(props)}
      update={update}
      openLog={() => {}}
    />
  );
}

const shown = ({ item, ...props }: Shown) =>
  item ? (
    <Pane {...props} item={item} />
  ) : (
    <GatewayProviderDialog
      clientId={props.clientId}
      connectionMode={props.connectionMode ?? "bearer"}
      revision={props.revision ?? "fixture-revision"}
      platforms={props.platforms ?? [props.clientId]}
      close={() => {}}
      added={props.added ?? (() => {})}
      save={saving(props)}
      notify={props.notify ?? (() => {})}
    />
  );

/**
 * Shows what is set of a provider as the page does: a saved one in its pane,
 * a new one in the dialog it is added in.
 */
export function openProvider(props: Shown) {
  const view = render(shown(props));
  if (!props.item && props.tab === "uses")
    fireEvent.click(screen.getByRole("tab", { name: "用途" }));
  return {
    ...view,
    /** The same provider as the gateway has it by then. */
    told: (next: Partial<Shown>) => view.rerender(shown({ ...props, ...next })),
  };
}

/** Changes the name alone: there is nothing to save where nothing changed. */
export const touch = (name = "fixture-name") =>
  fireEvent.change(screen.getByLabelText("名称"), { target: { value: name } });

/** On the gateway page: opens what is set of the gateway itself. */
export async function openSettings() {
  fireEvent.click(await screen.findByRole("button", { name: "网关设置" }));
  return within(await screen.findByRole("region", { name: "网关设置" }));
}

/** On the gateway page: opens a provider of the list, at a tab of its pane. */
export async function openPane(name: string, tab?: string) {
  fireEvent.click(await screen.findByRole("button", { name }));
  const pane = within(await screen.findByRole("region", { name }));
  if (tab) {
    fireEvent.click(pane.getByRole("tab", { name: tab }));
    await waitFor(() =>
      expect(pane.getByRole("tab", { name: tab })).toHaveAttribute(
        "aria-selected",
        "true",
      ),
    );
  }
  return pane;
}
