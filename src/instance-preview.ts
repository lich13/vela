import type { InstanceState, Machine } from "./bridge-contracts";

const local = (): InstanceState["connection"] => ({
  status: "local",
  version: null,
  error: null,
  unsupported: [],
});
const asked = new URLSearchParams(location.search);
/**
 * `?instance=connecting|connected|offline` opens on a server standing so, and
 * `&lacks=` names the commands, apart by commas, that it is too old to answer.
 */
const standing = (["connecting", "connected", "offline"] as const).find(
  (status) => status === asked.get("instance"),
);
const server: Machine = {
  id: "tokyo",
  name: "东京",
  kind: "linux",
  sshHost: "tokyo",
  fallbackHost: "tokyo-lan",
  useSudo: false,
};
let state: InstanceState = {
  revision: "instances-preview",
  active: standing ? server.id : "local",
  machines: standing ? [server] : [],
  connection: standing
    ? {
        ...local(),
        unsupported: asked.get("lacks")?.split(",") ?? [],
        status: standing,
        version: standing === "connected" ? "0.66.0" : null,
        error:
          standing === "offline" ? "无法连接 tokyo：连接超时" : null,
      }
    : local(),
};
/** What a shared command comes to while the server shown does not answer. */
export async function reachPreview() {
  if (state.active === "local" || state.connection.status === "connected")
    return;
  if (state.connection.status === "connecting") await new Promise(() => {});
  throw { code: "SSH", message: state.connection.error };
}
export const instanceCommands = [
  "get_instances",
  "save_instance",
  "delete_instance",
  "select_instance",
  "test_instance",
  "list_ssh_hosts",
  "copy_provider",
  "copy_account",
];
export function instancePreview(
  name: string,
  args: Record<string, unknown>,
  emit: (name: string, payload: unknown) => void,
): unknown {
  if (name === "get_instances") return structuredClone(state);
  if (name === "list_ssh_hosts") return ["tokyo", "tokyo-lan"];
  if (name === "copy_provider") return null;
  if (name === "copy_account") return "added";
  if (name === "test_instance") {
    // An alias named `unreachable` previews the failure.
    if (args.sshHost === "unreachable")
      throw { code: "SSH", message: "无法连接 unreachable：连接超时" };
    return { version: "0.66.0" };
  }
  if (args.expectedRevision !== state.revision)
    throw { code: "CONFLICT", message: "实例列表已更新，请重试" };
  let { active, machines } = state;
  if (name === "save_instance") {
    const machine = args.machine as Omit<Machine, "id"> & { id: string | null };
    const saved = { ...machine, id: machine.id ?? crypto.randomUUID() };
    machines = machine.id
      ? machines.map((m) => (m.id === saved.id ? saved : m))
      : [...machines, saved];
  } else if (name === "delete_instance") {
    machines = machines.filter((m) => m.id !== args.id);
    if (active === args.id) active = "local";
  } else active = String(args.id);
  state = {
    revision: crypto.randomUUID(),
    active,
    machines,
    connection:
      active === "local"
        ? local()
        : { ...local(), status: "connected", version: "0.66.0" },
  };
  emit("instance-state", structuredClone(state));
  return structuredClone(state);
}
