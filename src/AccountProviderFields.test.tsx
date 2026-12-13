import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import GatewayProviderDialog from "./GatewayProviderDialog";
import { accountSummary } from "./AccountProviderFields";
import { gatewayDemo } from "./test-fixtures";
import type { AccountStatus, ClientId, GatewayAccounts, Provider } from "./types";

vi.mock("./bridge", async () => (await import("./test-bridge")).bridge);

const EXPIRED = "ChatGPT 登录已过期，请在 Codex 官方模式下使用一次或重新登录该账号";
const login = (id: string, available = true): AccountStatus => ({
  id,
  label: `Fixture ${id}（${id}@example.invalid）`,
  email: `${id}@example.invalid`,
  available,
  message: available ? null : EXPIRED,
  expiresAt: available ? 4_102_444_800 : 1,
});
const codexAccounts: GatewayAccounts = {
  kinds: ["chatgpt_account"],
  chatgpt: [login("first"), login("second", false)],
  deepseek: null,
};
const dshAccounts: GatewayAccounts = {
  kinds: ["deepseek_account"],
  chatgpt: [],
  deepseek: {
    id: null,
    label: "",
    email: null,
    available: false,
    message: "请在 DeepSeek Harness 中重新登录",
    expiresAt: null,
  },
};
const chatgptProvider = (account: AccountStatus): Provider => ({
  ...gatewayDemo.providers[0],
  baseUrl: "",
  kind: "chatgpt_account",
  account,
});

function open(
  clientId: ClientId,
  accounts?: GatewayAccounts,
  item?: Provider,
) {
  const save = vi.fn().mockResolvedValue(undefined);
  render(
    <GatewayProviderDialog
      update={() => {}}
      notify={() => {}}
      clientId={clientId}
      connectionMode="bearer"
      dialog={{ kind: "provider", item }}
      accounts={accounts}
      revision="fixture-revision"
      close={() => {}}
      save={save}
    />,
  );
  return save;
}
const kindSelect = () => screen.getByRole("combobox", { name: "类型" });
const options = (select: HTMLElement) =>
  within(select)
    .getAllByRole("option")
    .map((option) => option.textContent);

describe("account providers", () => {
  it("adds a ChatGPT account bound to a saved login, with no address or key", async () => {
    const user = userEvent.setup();
    const save = open("codex", codexAccounts);
    expect(options(kindSelect())).toEqual(["普通供应商", "ChatGPT 账号"]);
    expect(screen.getByLabelText("base_url")).toBeTruthy();
    await user.selectOptions(kindSelect(), "chatgpt_account");
    expect(screen.queryByLabelText("base_url")).toBeNull();
    expect(screen.queryByLabelText("experimental_bearer_token")).toBeNull();
    expect(screen.queryByText("账号访问令牌（可选）")).toBeNull();
    const account = screen.getByRole("combobox", { name: /绑定账号/ });
    expect(options(account)).toEqual([
      "选择 ChatGPT 账号",
      "Fixture first（first@example.invalid）",
      "Fixture second（second@example.invalid）（已过期）",
    ]);
    // An ended login says so, and what to do.
    await user.selectOptions(account, "second");
    expect(screen.getByText(EXPIRED)).toBeTruthy();
    await user.selectOptions(account, "first");
    expect(screen.getByText(/登录有效至 .*，过期后不续期/)).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        op: "saveProvider",
        id: null,
        kind: "chatgpt_account",
        account: "first",
        baseUrl: "",
        token: "",
      }),
      "fixture-revision",
    );
    expect(save.mock.calls[0][0]).not.toHaveProperty("quotaAccessToken");
  });

  it("keeps a saved account's kind and says when its login left the list", async () => {
    const user = userEvent.setup();
    const save = open(
      "codex",
      codexAccounts,
      chatgptProvider({
        ...login("gone", false),
        label: "",
        email: null,
        message: "绑定的 ChatGPT 账号已不在账号列表中，请重新选择",
      }),
    );
    expect(kindSelect()).toHaveProperty("disabled", true);
    expect(kindSelect()).toHaveValue("chatgpt_account");
    expect(screen.queryByRole("button", { name: "端点" })).toBeNull();
    expect(screen.getByRole("button", { name: "白名单" })).toBeTruthy();
    const account = screen.getByRole("combobox", { name: /绑定账号/ });
    expect(account).toHaveValue("gone");
    expect(
      screen.getByText("绑定的 ChatGPT 账号已不在账号列表中，请重新选择"),
    ).toBeTruthy();
    await user.selectOptions(account, "first");
    await user.click(screen.getByRole("button", { name: "保存" }));
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        op: "saveProvider",
        id: gatewayDemo.providers[0].id,
        kind: "chatgpt_account",
        account: "first",
      }),
      "fixture-revision",
    );
  });

  it("adds DSH's own DeepSeek login and says where to sign in", async () => {
    const user = userEvent.setup();
    const save = open("dsh", dshAccounts);
    expect(options(kindSelect())).toEqual(["普通供应商", "DeepSeek 账号"]);
    await user.selectOptions(kindSelect(), "deepseek_account");
    expect(screen.queryByLabelText(/base_url/)).toBeNull();
    expect(screen.queryByLabelText("api_key")).toBeNull();
    expect(screen.queryByRole("combobox", { name: /绑定账号/ })).toBeNull();
    expect(screen.getByText("请在 DeepSeek Harness 中重新登录")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "保存" }));
    const sent = save.mock.calls[0][0];
    expect(sent).toMatchObject({
      op: "saveDshProvider",
      kind: "deepseek_account",
      baseUrl: "",
      token: "",
    });
    expect(sent).not.toHaveProperty("account");
  });

  it("offers no kind where the instance knows none, nor to other clients", () => {
    open("codex");
    expect(screen.queryByRole("combobox", { name: "类型" })).toBeNull();
    expect(screen.getByLabelText("base_url")).toBeTruthy();
  });

  it("offers the kinds of the client's own alone", () => {
    open("claude", codexAccounts);
    expect(screen.queryByRole("combobox", { name: "类型" })).toBeNull();
  });

  it("shows an account in the list by its login, or by why it has none", () => {
    expect(accountSummary(gatewayDemo.providers[0])).toBe("");
    expect(accountSummary(chatgptProvider(login("first")))).toBe(
      "Fixture first（first@example.invalid）",
    );
    expect(accountSummary(chatgptProvider(login("second", false)))).toBe(
      EXPIRED,
    );
    expect(
      accountSummary({
        ...gatewayDemo.providers[0],
        kind: "deepseek_account",
        account: { ...dshAccounts.deepseek!, available: true, message: null },
      }),
    ).toBe("DeepSeek Harness 当前登录");
  });
});
