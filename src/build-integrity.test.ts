import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { build } from "vite";
import { describe, expect, it } from "vitest";

describe("production bundle CSS & chunk preload integrity", () => {
  it("wires every extracted CSS asset into index.html or JS preload maps and isolates QuickEntry from AppEntry shell styles", async () => {
    const mainSource = readFileSync(
      resolve(process.cwd(), "src/main.tsx"),
      "utf8",
    );
    expect(mainSource).not.toMatch(/\?\s*import\s*\(/);

    const result = await build({
      logLevel: "silent",
      build: { write: false },
    });
    const outputs = Array.isArray(result)
      ? result.flatMap((r) => ("output" in r ? r.output : []))
      : "output" in result
        ? result.output
        : [];

    const cssAssets = outputs
      .filter((item) => item.type === "asset" && item.fileName.endsWith(".css"))
      .map((item) => item.fileName);
    expect(cssAssets.length).toBeGreaterThan(0);

    const htmlAsset = outputs.find(
      (item) => item.type === "asset" && item.fileName === "index.html",
    );
    const htmlCode =
      htmlAsset && htmlAsset.type === "asset" ? String(htmlAsset.source) : "";
    const jsChunks = outputs.filter((item) => item.type === "chunk");

    // An inline <style> makes Tauri add a nonce to style-src, which voids
    // 'unsafe-inline' and blocks the styles CodeMirror injects at runtime. The
    // layer order therefore ships in the stylesheet index.html links directly.
    expect(htmlCode).not.toMatch(/<style/i);
    const linkedCss = (htmlCode.match(/<link\b[^>]*>/g) ?? [])
      .filter((tag) => /\brel=["']?stylesheet\b/.test(tag))
      .map((tag) => /\bhref=["']?\/?([^"'\s>]+)/.exec(tag)?.[1])
      .map((href) => {
        const asset = outputs.find(
          (item) => item.type === "asset" && item.fileName === href,
        );
        return asset && asset.type === "asset" ? String(asset.source) : "";
      })
      .join("\n")
      .replace(/\s*,\s*/g, ",");
    const layerOrder = "@layer tokens,base,layout,pages,modifiers";
    expect(linkedCss).toContain(layerOrder);
    expect(linkedCss.indexOf("@layer")).toBe(linkedCss.indexOf(layerOrder));

    const combinedCode =
      htmlCode + "\n" + jsChunks.map((chunk) => chunk.code).join("\n");

    const orphanCss = cssAssets.filter((cssFile) => {
      const base = cssFile.replace(/^assets\//, "");
      return !combinedCode.includes(cssFile) && !combinedCode.includes(base);
    });
    expect(orphanCss).toEqual([]);

    const quickCss = cssAssets.find((name) =>
      /^assets\/QuickEntry-.*\.css$/.test(name),
    );
    const speedCss = cssAssets.find((name) =>
      /^assets\/Speedometer-.*\.css$/.test(name),
    );
    const appCss = cssAssets.find((name) =>
      /^assets\/AppEntry-.*\.css$/.test(name),
    );
    expect(quickCss).toBeDefined();
    expect(speedCss).toBeDefined();
    expect(appCss).toBeDefined();

    // Verify QuickEntry's preload call in the entry chunk maps to QuickEntry.css & Speedometer.css, NOT AppEntry.css.
    const entryChunk = jsChunks.find((chunk) => chunk.isEntry);
    expect(entryChunk).toBeDefined();
    const code = entryChunk!.code;
    const depsTableMatch = /\.f=(\[["'`]assets\/[^\]]+\])/.exec(code);
    expect(depsTableMatch).not.toBeNull();
    const depsTable = JSON.parse(
      depsTableMatch![1].replace(/`/g, '"'),
    ) as string[];

    const quickPreloadMatch =
      /\(\)=>import\(["'`]\.\/QuickEntry-[^"'`]+\.js["'`]\),[A-Za-z0-9_$]+\((\[[0-9,]+\])\)/.exec(
        code,
      );
    expect(quickPreloadMatch).not.toBeNull();
    const quickDepIndices = JSON.parse(quickPreloadMatch![1]) as number[];
    const quickDeps = quickDepIndices.map((idx) => depsTable[idx]);

    expect(quickDeps).toContain(quickCss);
    expect(quickDeps).toContain(speedCss);
    expect(quickDeps).not.toContain(appCss);

    // Ensure no chunk references removed public/icon.svg path instead of bundled assets/icon.svg.
    for (const chunk of jsChunks) {
      expect(chunk.code).not.toContain('"/icon.svg"');
      expect(chunk.code).not.toContain("'/icon.svg'");
      expect(chunk.code).not.toContain("`/icon.svg`");
    }
  }, 30_000);
});
