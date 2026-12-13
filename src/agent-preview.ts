import type { AgentUpdateResult, AgentVersion, ClientId } from "./types";

export const agentCommands = ["check_agent_versions", "update_agent"];

const versions: Record<ClientId, Omit<AgentVersion, "client">> = {
  codex: {
    status: "available",
    installed: "0.175.0",
    latest: "0.177.4",
    source: "npm",
    updatable: true,
    command: null,
    note: null,
    error: null,
  },
  claude: {
    status: "available",
    installed: "2.1.340",
    latest: "2.1.346",
    source: "apt",
    updatable: false,
    command: "sudo apt update && sudo apt install --only-upgrade claude-code",
    note: "由系统软件包 claude-code 安装，需要管理员权限，请用 APT 更新",
    error: null,
  },
  agy: {
    status: "available",
    installed: "1.5.28",
    latest: "1.5.30",
    source: "official",
    updatable: true,
    command: null,
    note: null,
    error: null,
  },
  grok: {
    status: "available",
    installed: "1.0.106",
    latest: "1.0.112",
    source: "official",
    updatable: true,
    command: null,
    note: null,
    error: null,
  },
  dsh: {
    status: "upToDate",
    installed: "0.3.0-rc.1",
    latest: "0.2.2-rc.5",
    source: "app",
    updatable: false,
    command: null,
    note: "随 DeepSeek Harness App 更新",
    error: null,
  },
  pi: {
    status: "available",
    installed: "1.9.0",
    latest: "1.10.0",
    source: "homebrew",
    updatable: false,
    command: "brew upgrade pi-coding-agent",
    note: "安装目录不可写，请自行更新",
    error: null,
  },
};

/** Codex updates, agy says it is up to date, Grok fails. */
export async function agentPreview(
  name: string,
  args: Record<string, unknown>,
): Promise<unknown> {
  await new Promise((done) => setTimeout(done, 400));
  if (name === "check_agent_versions")
    return (args.clients as ClientId[]).map((client) => ({
      client,
      ...versions[client],
    }));
  const client = args.client as ClientId;
  const row = versions[client];
  const result: AgentUpdateResult = {
    client,
    status: "failed",
    before: row.installed,
    after: row.installed,
    code: 1,
    output:
      "error: could not reach the release server\nfetch https://***@example.invalid/cli?***",
    error: null,
    version: { client, ...row },
  };
  if (client === "codex") {
    versions.codex = { ...row, status: "upToDate", installed: row.latest };
    return {
      ...result,
      status: "updated",
      after: row.latest,
      code: 0,
      output: null,
      version: { client, ...versions.codex },
    };
  }
  if (client === "agy")
    return {
      ...result,
      status: "unchanged",
      code: 0,
      output: "agy is up to date",
    };
  return result;
}
