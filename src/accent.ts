import { command, subscribe } from "./bridge";

type Rgb = [number, number, number];
const parse = (hex: string): Rgb | null => {
  const m = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(hex);
  return m && [parseInt(m[1], 16), parseInt(m[2], 16), parseInt(m[3], 16)];
};
const hex = (c: Rgb) =>
  "#" + c.map((v) => Math.round(v).toString(16).padStart(2, "0")).join("");
const mix = (a: Rgb, b: Rgb, share: number) =>
  a.map((v, i) => v * share + b[i] * (1 - share)) as Rgb;
const luminance = (c: Rgb) => {
  const [r, g, b] = c.map((v) => {
    const s = v / 255;
    return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
export const contrast = (a: Rgb, b: Rgb) => {
  const [low, high] = [luminance(a), luminance(b)].sort((x, y) => x - y);
  return (high + 0.05) / (low + 0.05);
};

const WHITE: Rgb = [255, 255, 255];
const BLACK: Rgb = [0, 0, 0];
const INK: Rgb = [29, 29, 31];
/** The grounds of `tokens.css` that text in the accent is read on. */
const GROUNDS = {
  light: [
    [246, 246, 247],
    [240, 240, 242],
    [255, 255, 255],
  ],
  dark: [
    [30, 30, 30],
    [36, 36, 36],
    [41, 41, 41],
  ],
} satisfies Record<string, Rgb[]>;
const READABLE = 4.5;

/** `color` moved towards `end` until `reads`, in steps too small to see. */
function until(color: Rgb, end: Rgb, reads: (c: Rgb) => boolean): Rgb {
  for (let share = 1; share > 0; share -= 0.02) {
    const next = mix(color, end, share);
    if (reads(next)) return next;
  }
  return end;
}

/**
 * The colours the pages take from the system's accent: as text, which has to
 * read on every ground and on a tint of itself, and as the ground of a
 * button with its own text on it. A colour already light, like yellow, keeps
 * its look under dark text instead of being darkened for white.
 */
export function accentColors(system: string) {
  const color = parse(system);
  if (!color) return null;
  const text = (theme: keyof typeof GROUNDS, end: Rgb) =>
    until(color, end, (c) =>
      GROUNDS[theme].every(
        (g) =>
          contrast(c, g) >= READABLE &&
          contrast(c, mix(c, g, 0.13)) >= READABLE,
      ),
    );
  const light = luminance(color) > 0.4;
  const fill = light
    ? color
    : until(color, BLACK, (c) => contrast(c, WHITE) >= READABLE);
  const on = light ? INK : WHITE;
  return {
    "--accent-light": hex(text("light", BLACK)),
    "--accent-dark": hex(text("dark", WHITE)),
    "--accent-fill-light": hex(fill),
    "--accent-fill-dark": hex(fill),
    "--on-accent-light": hex(on),
    "--on-accent-dark": hex(on),
  };
}

const wear = (system: string | null) => {
  const colors = system ? accentColors(system) : null;
  if (!colors) return;
  for (const [name, value] of Object.entries(colors))
    document.documentElement.style.setProperty(name, value);
};

/** Has the window wear the system's accent, now and as it changes. */
export function followAccent() {
  let told = false;
  void subscribe("accent-color", (next) => {
    told = true;
    wear(next);
  });
  void command("get_accent_color")
    .then((color) => {
      if (!told) wear(color);
    })
    .catch(() => {});
}
