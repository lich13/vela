import sharp from "sharp";
import { mkdir, readFile, writeFile } from "node:fs/promises";

await mkdir("src-tauri/icons", { recursive: true });
const svg = await readFile("assets/icon.svg");
const tray = await readFile("assets/tray.svg", "utf8");

const iconSizes = [16, 32, 48, 64, 128, 256, 512, 1024];
const icons = new Map(
  await Promise.all(
    iconSizes.map(async (size) => [
      size,
      await sharp(svg).resize(size, size).png().toBuffer(),
    ]),
  ),
);

await Promise.all([
  writeFile("src-tauri/icons/32x32.png", icons.get(32)),
  writeFile("src-tauri/icons/128x128.png", icons.get(128)),
  writeFile("src-tauri/icons/128x128@2x.png", icons.get(256)),
  sharp(Buffer.from(tray))
    .resize(22, 22)
    .png()
    .toFile("src-tauri/icons/tray.png"),
  sharp(Buffer.from(tray))
    .resize(32, 32)
    .png()
    .toFile("src-tauri/icons/tray-black.png"),
  sharp(Buffer.from(tray.replaceAll("#000", "#fff")))
    .resize(32, 32)
    .png()
    .toFile("src-tauri/icons/tray-white.png"),
]);

// PNG-compressed ICO entries, supported by Windows Vista and later.
const icoSizes = [16, 32, 48, 64, 128, 256];
const images = icoSizes.map((s) => icons.get(s));
const head = Buffer.alloc(6 + 16 * images.length);
head.writeUInt16LE(1, 2);
head.writeUInt16LE(images.length, 4);
let offset = head.length;
images.forEach((data, i) => {
  const p = 6 + 16 * i,
    s = icoSizes[i];
  head[p] = s === 256 ? 0 : s;
  head[p + 1] = head[p];
  head.writeUInt16LE(1, p + 4);
  head.writeUInt16LE(32, p + 6);
  head.writeUInt32LE(data.length, p + 8);
  head.writeUInt32LE(offset, p + 12);
  offset += data.length;
});
await writeFile("src-tauri/icons/icon.ico", Buffer.concat([head, ...images]));

const chunks = [];
for (const [type, size] of [
  ["icp4", 16],
  ["icp5", 32],
  ["icp6", 64],
  ["ic07", 128],
  ["ic08", 256],
  ["ic09", 512],
  ["ic10", 1024],
]) {
  // 256 colours, dithered: a third of the bytes and nothing to see of it.
  const data = await sharp(icons.get(size))
      .png({ palette: true, effort: 10 })
      .toBuffer(),
    h = Buffer.alloc(8);
  h.write(type);
  h.writeUInt32BE(data.length + 8, 4);
  chunks.push(h, data);
}
const h = Buffer.alloc(8);
h.write("icns");
h.writeUInt32BE(8 + chunks.reduce((s, b) => s + b.length, 0), 4);
await writeFile("src-tauri/icons/icon.icns", Buffer.concat([h, ...chunks]));
console.log("Vela Pulsar: Tauri icons, ICNS and ICO generated in memory");
