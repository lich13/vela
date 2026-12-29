import { useEffect, useRef, useState, type ComponentType } from "react";
import type { CodeMirrorSurfaceProps } from "./CodeMirrorSurface";

type CodeMirrorSurfaceComponent = ComponentType<CodeMirrorSurfaceProps>;

let cached: CodeMirrorSurfaceComponent | null = null;
let pending: Promise<CodeMirrorSurfaceComponent> | null = null;

function loadCodeMirrorSurface(): Promise<CodeMirrorSurfaceComponent> {
  pending ??= import("./CodeMirrorSurface").then((mod) => {
    cached = mod.default;
    return cached;
  }).catch((error) => {
    pending = null;
    throw error;
  });
  return pending;
}

export function useCodeMirrorSurface(
  onError: (error: unknown) => void,
): CodeMirrorSurfaceComponent | null {
  const [Surface, setSurface] = useState<CodeMirrorSurfaceComponent | null>(
    () => cached,
  );
  const onErrorRef = useRef(onError);
  onErrorRef.current = onError;

  useEffect(() => {
    if (Surface) return;
    let active = true;
    loadCodeMirrorSurface().then(
      (Loaded) => active && setSurface(() => Loaded),
      (error) => active && onErrorRef.current(error),
    );
    return () => {
      active = false;
    };
  }, [Surface]);
  return Surface;
}
