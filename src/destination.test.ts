import { expect, it } from "vitest";
import type { NoticeTarget } from "./bridge-contracts";
import { noticeDestination } from "./destination";

const target: NoticeTarget = {
  instance: "local",
  page: "gateway",
  clientId: "codex",
  providerId: "fixture",
};

it("sends a clicked notice to what it is of, and what is to be done there", () => {
  const provider = { id: "fixture", action: "edit" };
  expect(noticeDestination({ ...target, action: "edit" })).toEqual({
    page: "gateway",
    clientId: "codex",
    provider,
  });
  expect(noticeDestination({ ...target, providerId: null })).toEqual({
    page: "gateway",
    clientId: "codex",
  });
  for (const page of ["overview", "instances"] as const)
    expect(noticeDestination({ ...target, page })).toEqual({ page });
});
