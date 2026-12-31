import type { ClientId } from "./types";

/** A Vertex AI address by what it is built from. */
export type VertexPlace = {
  region: string;
  project: string;
  /** The region is typed rather than picked. */
  custom: boolean;
};

export const VERTEX_REGIONS = [
  "global",
  "us-east5",
  "us-central1",
  "us-east1",
  "us-west1",
  "europe-west1",
  "europe-west4",
  "asia-southeast1",
  "asia-northeast1",
];
const VERTEX_HOST = "aiplatform.googleapis.com";

/** Whose models a client's providers are reached for through Vertex AI. */
export const vertexPublisher = (clientId: ClientId) =>
  clientId === "claude" ? "anthropic" : clientId === "agy" ? "google" : null;

/** The Vertex AI address of a publisher; the express form when no project is given. */
export const vertexUrl = (
  publisher: string,
  { region, project }: Pick<VertexPlace, "region" | "project">,
) => {
  region = region.trim();
  project = project.trim();
  if (!project) return `https://${VERTEX_HOST}/v1/publishers/${publisher}`;
  if (!region) return "";
  const host = region === "global" ? VERTEX_HOST : `${region}-${VERTEX_HOST}`;
  return `https://${host}/v1/projects/${project}/locations/${region}/publishers/${publisher}`;
};

/** Whether an address is one Vertex AI has Claude's models at, however it was written: `gateway::vertex::anthropic`. */
export const isClaudeOnVertex = (url: string) =>
  /\/publishers\/anthropic\/*$/.test(url.trim());

/** What an address `vertexUrl` builds was built from, or null for any other. */
export const parseVertexUrl = (
  publisher: string,
  url: string,
): VertexPlace | null => {
  const address = url.trim().replace(/\/+$/, "");
  const express = { region: "global", project: "", custom: false };
  if (address === vertexUrl(publisher, express)) return express;
  const match =
    /^https:\/\/[^/]+\/v1\/projects\/([^/]+)\/locations\/([^/]+)\/publishers\/[^/]+$/.exec(
      address,
    );
  if (!match) return null;
  const [, project, region] = match;
  return address === vertexUrl(publisher, { region, project })
    ? { region, project, custom: !VERTEX_REGIONS.includes(region) }
    : null;
};
