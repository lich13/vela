import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ClientId, GatewayState } from "./types";
import { calls, deferred, mock } from "./test-bridge";
import { pick } from "./test-menu";

vi.mock("./bridge", async () => (await import("./test-bridge")).unfrozenBridge);
vi.mock("./confirmation", () => ({ confirmAction: mock.confirm }));
import Gateway from "./Gateway";
import { hasDrafts } from "./drafts";
import {
  claudeGatewayDemo,
  gatewayDemo,
  grokGatewayDemo,
  piGatewayDemo,
  showDocument,
} from "./test-fixtures";
import { openPane, touch } from "./test-provider";

type CommandArgs = {
  clientId?: ClientId;
  providerId?: string;
  expectedRevision?: string | null;
  edit?: Record<string, unknown>;
};

let gateways: Record<ClientId, GatewayState>;
let revealToken: (clientId: ClientId) => Promise<string>;
let nextUpdateError: unknown | null;

const tokenLabel = (clientId: ClientId) =>
  clientId === "claude" ? "ANTHROPIC_AUTH_TOKEN" : "experimental_bearer_token";
const baseUrlLabel = (clientId: ClientId) =>
  clientId === "claude" ? "ANTHROPIC_BASE_URL" : "base_url";

function emit(name: string, value: unknown) {
  act(() => {
    mock.listeners.get(name)?.(value);
  });
}

async function openConnection(clientId: ClientId) {
  const provider = gateways[clientId].providers[0];
  await openPane(provider.name, "连接");
  return provider;
}

function selectInitialClient(clientId: ClientId) {
  localStorage.setItem("vela.main.client", clientId);
}

beforeEach(() => {
  localStorage.clear();
  showDocument();
  gateways = {
    codex: structuredClone(gatewayDemo),
    claude: structuredClone(claudeGatewayDemo),
    agy: { ...structuredClone(grokGatewayDemo), clientId: "agy" },
    grok: structuredClone(grokGatewayDemo),
    dsh: { ...structuredClone(grokGatewayDemo), clientId: "dsh" },
    pi: structuredClone(piGatewayDemo),
  };
  revealToken = async (clientId) => `fixture-stored-${clientId}-token`;
  nextUpdateError = null;
  mock.command.mockReset();
  mock.listeners.clear();
  mock.confirm.mockReset().mockResolvedValue(true);
  mock.command.mockImplementation(async (name: string, args?: CommandArgs) => {
    const clientId = args?.clientId ?? "codex";
    const current = gateways[clientId];
    if (name === "get_gateway") return structuredClone(current);
    if (name === "reveal_provider_token") return revealToken(clientId);
    if (name === "update_gateway") {
      if (nextUpdateError) {
        const error = nextUpdateError;
        nextUpdateError = null;
        current.revision = "fixture-fresh-revision";
        throw error;
      }
      return structuredClone(current);
    }
  });
});

afterEach(() => {
  localStorage.clear();
  showDocument();
});

describe("gateway provider token visibility", () => {
  it.each(["codex", "claude"] as const)(
    "keeps a new %s credential masked and submits only user input",
    async (clientId) => {
      selectInitialClient(clientId);
      const user = userEvent.setup();
      render(<Gateway notify={() => {}} />);

      await pick(user, "添加", "手动填写");
      await screen.findByRole("dialog", { name: "添加供应商" });
      const token = screen.getByLabelText(tokenLabel(clientId));
      expect(token).toHaveAttribute("type", "password");

      const show = screen.getByRole("button", { name: "显示 Token" });
      expect(show.textContent).toBe("");
      await user.click(show);
      expect(token).toHaveAttribute("type", "text");
      await user.type(token, `fixture-user-${clientId}-token`);
      expect(token).toHaveValue(`fixture-user-${clientId}-token`);
      expect(
        mock.command.mock.calls.some(
          ([name]) => name === "reveal_provider_token",
        ),
      ).toBe(false);

      const hide = screen.getByRole("button", { name: "隐藏 Token" });
      expect(hide.textContent).toBe("");
      await user.click(hide);
      expect(token).toHaveAttribute("type", "password");
      expect(token).toHaveValue(`fixture-user-${clientId}-token`);

      const name = `fixture ${clientId} provider`;
      const baseUrl = "https://new.example.invalid/v1";
      await user.type(screen.getByLabelText("名称"), name);
      await user.type(screen.getByLabelText(baseUrlLabel(clientId)), baseUrl);
      await user.click(screen.getByRole("button", { name: "保存" }));

      await waitFor(() =>
        expect(mock.command).toHaveBeenCalledWith("update_gateway", {
          clientId,
          edit: {
            op: "saveProvider",
            bufferCompleteResponse: false,
            id: null,
            baseUrl,
            token: `fixture-user-${clientId}-token`,
            endlessMode: false,
            upstreamRetrySeconds: 33,
            limitRetrySeconds: 33,
            limitRestSeconds: 8,
            normalRetrySeconds: 3,
            riskCodes: clientId === "claude" ? [520] : [],
            retryIntensity: 5,
            takeCompaction: true,
            compactionModel: "",
            compactionEffort: "",
            takeAuxiliary: true,
            auxiliaryModel: "",
            auxiliaryEffort: "",
            takeWebSearch: true,
            webSearchModel: "",
            webSearchEffort: "",
            ...(clientId === "claude"
              ? {
                  endOnMessageStop: false,
                  filterCountTokens: false,
                  bufferCompleteResponse: false,
                }
              : {}),
            name,
          },
          expectedRevision: gateways[clientId].revision,
        }),
      );
    },
  );

  it.each(["codex", "claude"] as const)(
    "reveals an existing %s credential only on request and never saves the revealed value",
    async (clientId) => {
      selectInitialClient(clientId);
      const user = userEvent.setup();
      render(<Gateway notify={() => {}} />);
      const provider = await openConnection(clientId);
      const token = screen.getByLabelText(tokenLabel(clientId));
      expect(token).toHaveAttribute("type", "password");
      expect(token).toHaveValue("");

      const show = screen.getByRole("button", { name: "显示 Token" });
      expect(show.textContent).toBe("");
      await user.click(show);
      await waitFor(() =>
        expect(token).toHaveValue(`fixture-stored-${clientId}-token`),
      );
      expect(mock.command).toHaveBeenCalledWith("reveal_provider_token", {
        clientId,
        providerId: provider.id,
        expectedRevision: gateways[clientId].revision,
      });
      // Looking at it is no edit: there is nothing to save.
      expect(hasDrafts()).toBe(false);
      expect(screen.queryByRole("button", { name: "保存" })).toBeNull();
      expect(calls("update_gateway")).toHaveLength(0);

      touch();
      await user.click(screen.getByRole("button", { name: "保存" }));
      await waitFor(() =>
        expect(mock.command).toHaveBeenCalledWith(
          "update_gateway",
          expect.objectContaining({
            clientId,
            expectedRevision: gateways[clientId].revision,
            edit: expect.objectContaining({
              op: "saveProvider",
              id: provider.id,
              baseUrl: provider.baseUrl,
              token: "",
            }),
          }),
        ),
      );
    },
  );

  it("keeps a revealed value separate from a typed replacement across a save conflict and retry", async () => {
    selectInitialClient("codex");
    nextUpdateError = {
      code: "CONFLICT",
      message: "网关设置已变化，请使用最新状态重试",
    };
    const user = userEvent.setup();
    render(<Gateway notify={() => {}} />);
    const provider = await openConnection("codex");
    const token = screen.getByLabelText(tokenLabel("codex"));

    await user.click(screen.getByRole("button", { name: "显示 Token" }));
    await waitFor(() =>
      expect(token).toHaveValue("fixture-stored-codex-token"),
    );
    await user.clear(token);
    await user.type(token, "fixture-user-replacement-token");
    await user.click(screen.getByRole("button", { name: "保存" }));

    expect(await screen.findByRole("alert")).toHaveTextContent(
      "网关设置已变化",
    );
    expect(token).toHaveValue("fixture-user-replacement-token");
    await user.click(screen.getByRole("button", { name: "重试" }));
    await waitFor(() => expect(hasDrafts()).toBe(false));
    // Saved, it is as any saved token: neither shown nor held here.
    expect(token).toHaveAttribute("type", "password");
    expect(token).toHaveValue("");

    const updates = calls("update_gateway");
    expect(updates).toHaveLength(2);
    expect(updates[0][1]).toMatchObject({
      clientId: "codex",
      expectedRevision: "preview-gateway",
      edit: expect.objectContaining({
        id: provider.id,
        token: "fixture-user-replacement-token",
      }),
    });
    expect(updates[1][1]).toMatchObject({
      clientId: "codex",
      expectedRevision: "fixture-fresh-revision",
      edit: expect.objectContaining({
        id: provider.id,
        token: "fixture-user-replacement-token",
      }),
    });
  });

  it.each([
    ["read failure", { code: "TOKEN", message: "读取凭据失败" }],
    ["revision conflict", { code: "CONFLICT", message: "网关设置已变化" }],
  ])("keeps the credential hidden after a reveal %s", async (_label, error) => {
    selectInitialClient("codex");
    revealToken = async () => {
      throw error;
    };
    const user = userEvent.setup();
    render(<Gateway notify={() => {}} />);
    await openConnection("codex");
    const token = screen.getByLabelText(tokenLabel("codex"));

    await user.click(screen.getByRole("button", { name: "显示 Token" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(error.message);
    expect(token).toHaveAttribute("type", "password");
    expect(token).toHaveValue("");
    expect(
      mock.command.mock.calls.some(([name]) => name === "update_gateway"),
    ).toBe(false);
  });

  it.each(["document visibilitychange", "native app-visibility"] as const)(
    "clears a revealed value and keeps a typed draft when the %s reports hidden",
    async (visibilitySource) => {
      selectInitialClient("codex");
      const user = userEvent.setup();
      render(<Gateway notify={() => {}} />);
      await openConnection("codex");
      const token = screen.getByLabelText(tokenLabel("codex"));
      await user.click(screen.getByRole("button", { name: "显示 Token" }));
      await waitFor(() =>
        expect(token).toHaveValue("fixture-stored-codex-token"),
      );
      await user.clear(token);
      await user.type(token, "fixture-user-draft-token");

      if (visibilitySource === "document visibilitychange") {
        showDocument(false);
        act(() => document.dispatchEvent(new Event("visibilitychange")));
      } else {
        emit("app-visibility", false);
      }

      expect(token).toHaveAttribute("type", "password");
      expect(token).toHaveValue("fixture-user-draft-token");
    },
  );

  it("puts what was shown away with the edit it was shown in, and one still being read as well", async () => {
    selectInitialClient("codex");
    const user = userEvent.setup();
    render(<Gateway notify={() => {}} />);
    await openConnection("codex");
    const token = () => screen.getByLabelText(tokenLabel("codex"));

    await user.click(screen.getByRole("button", { name: "显示 Token" }));
    await waitFor(() =>
      expect(token()).toHaveValue("fixture-stored-codex-token"),
    );
    touch();
    await user.click(screen.getByRole("button", { name: "取消" }));
    await waitFor(() => expect(hasDrafts()).toBe(false));
    expect(token()).toHaveAttribute("type", "password");
    expect(token()).toHaveValue("");

    const { promise, resolve } = deferred<string>();
    revealToken = () => promise;
    await user.click(screen.getByRole("button", { name: "显示 Token" }));
    touch();
    await user.click(screen.getByRole("button", { name: "取消" }));
    await waitFor(() => expect(hasDrafts()).toBe(false));
    await act(async () => resolve("fixture-late-token"));
    expect(token()).toHaveAttribute("type", "password");
    expect(token()).toHaveValue("");
  });

  it("clears the revealed value when explicitly hidden while retaining typed input", async () => {
    selectInitialClient("codex");
    const user = userEvent.setup();
    render(<Gateway notify={() => {}} />);
    await openConnection("codex");
    const token = screen.getByLabelText(tokenLabel("codex"));

    await user.click(screen.getByRole("button", { name: "显示 Token" }));
    await waitFor(() =>
      expect(token).toHaveValue("fixture-stored-codex-token"),
    );
    await user.click(screen.getByRole("button", { name: "隐藏 Token" }));
    expect(token).toHaveAttribute("type", "password");
    expect(token).toHaveValue("");

    await user.click(screen.getByRole("button", { name: "显示 Token" }));
    await waitFor(() =>
      expect(token).toHaveValue("fixture-stored-codex-token"),
    );
    await user.clear(token);
    await user.type(token, "fixture-user-draft-token");
    await user.click(screen.getByRole("button", { name: "隐藏 Token" }));
    expect(token).toHaveAttribute("type", "password");
    expect(token).toHaveValue("fixture-user-draft-token");
  });

  it("shows a saved access token on request, read apart from the provider's token", async () => {
    selectInitialClient("codex");
    gateways.codex.providers[0].hasQuotaAccessToken = true;
    mock.command.mockImplementation(async (name: string, args?: CommandArgs) =>
      name === "get_gateway"
        ? structuredClone(gateways.codex)
        : name === "reveal_provider_token"
          ? (args as { quotaAccess?: boolean }).quotaAccess
            ? "fixture-stored-access-token"
            : "fixture-stored-codex-token"
          : undefined,
    );
    const user = userEvent.setup();
    render(<Gateway notify={() => {}} />);
    const provider = await openConnection("codex");
    const access = screen.getByLabelText(/^账号访问令牌/);
    expect(access).toHaveAttribute("type", "password");

    await user.click(screen.getByRole("button", { name: "显示访问令牌" }));
    await waitFor(() =>
      expect(access).toHaveValue("fixture-stored-access-token"),
    );
    expect(access).toHaveAttribute("type", "text");
    expect(mock.command).toHaveBeenCalledWith("reveal_provider_token", {
      clientId: "codex",
      providerId: provider.id,
      expectedRevision: "preview-gateway",
      quotaAccess: true,
    });
    // The provider's own token stays as it was.
    expect(screen.getByLabelText(tokenLabel("codex"))).toHaveValue("");

    await user.click(screen.getByRole("button", { name: "隐藏访问令牌" }));
    expect(access).toHaveAttribute("type", "password");
    expect(access).toHaveValue("");

    // What is typed is shown without asking for the saved one.
    await user.type(access, "fixture-typed-access-token");
    await user.click(screen.getByRole("button", { name: "显示访问令牌" }));
    expect(access).toHaveValue("fixture-typed-access-token");
    expect(
      calls("reveal_provider_token"),
    ).toHaveLength(1);
  });

  it.each(["another provider", "the list", "another client"] as const)(
    "ignores a late reveal response after leaving for %s",
    async (left) => {
      selectInitialClient("codex");
      const pending = deferred<string>();
      revealToken = () => pending.promise;
      const user = userEvent.setup();
      render(<Gateway notify={() => {}} />);
      await openConnection("codex");
      await user.click(screen.getByRole("button", { name: "显示 Token" }));
      await waitFor(() =>
        expect(mock.command).toHaveBeenCalledWith(
          "reveal_provider_token",
          expect.objectContaining({ clientId: "codex" }),
        ),
      );

      if (left === "another provider")
        await openPane(gateways.codex.providers[1].name);
      else if (left === "the list") {
        const before = screen.getByLabelText(tokenLabel("codex"));
        fireEvent.click(
          screen.getByRole("button", { name: "返回供应商列表" }),
        );
        await waitFor(() => expect(before).not.toBeInTheDocument());
      } else {
        fireEvent.click(screen.getByRole("button", { name: "Claude Code" }));
        await screen.findByRole("button", {
          name: gateways.claude.providers[0].name,
        });
      }
      expect(mock.confirm).not.toHaveBeenCalled();

      await act(async () => {
        pending.resolve("fixture-late-codex-token");
        await pending.promise;
      });
      expect(
        screen.queryByDisplayValue("fixture-late-codex-token"),
      ).not.toBeInTheDocument();

      if (left === "another client")
        await user.click(screen.getByRole("button", { name: "Codex" }));
      await openConnection("codex");
      const token = screen.getByLabelText(tokenLabel("codex"));
      expect(token).toHaveAttribute("type", "password");
      expect(token).toHaveValue("");
    },
  );
});
