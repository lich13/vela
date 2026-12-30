import { tr } from "./i18n";
import type { CodeMirrorSurfaceProps } from "./CodeMirrorSurface";
import { useCodeMirrorSurface } from "./codeMirrorLoader";

/** The source editor, which comes with the first file shown as its text. */
export default function ConfigSource({
  onLoadError,
  ...props
}: CodeMirrorSurfaceProps & { onLoadError: (error: unknown) => void }) {
  const Surface = useCodeMirrorSurface(onLoadError);
  return (
    <div className="editor-body">
      {Surface ? (
        <Surface {...props} />
      ) : (
        <div className="empty">{tr`正在加载编辑器…`}</div>
      )}
    </div>
  );
}
