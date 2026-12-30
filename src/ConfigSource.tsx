import { tr } from "./i18n";
import { useContext } from "react";
import type { CodeMirrorSurfaceProps } from "./CodeMirrorSurface";
import { useCodeMirrorSurface } from "./codeMirrorLoader";
import { SourcePlace } from "./config-place";

/** The source editor, which comes with the first file shown as its text. */
export default function ConfigSource({
  onLoadError,
  ...props
}: CodeMirrorSurfaceProps & { onLoadError: (error: unknown) => void }) {
  const Surface = useCodeMirrorSurface(onLoadError);
  const { at } = useContext(SourcePlace);
  return (
    <div className="editor-body">
      {Surface ? (
        <Surface {...props} at={at} />
      ) : (
        <div className="empty">{tr`正在加载编辑器…`}</div>
      )}
    </div>
  );
}
