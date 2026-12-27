import { RotateCw } from "lucide-react";

/** In place of a page whose first read failed: why, and a way to read again. */
export default function LoadFailure({
  message,
  retry,
}: {
  message: string;
  retry: () => void;
}) {
  return (
    <div className="empty" role="alert">
      <strong>{message}</strong>
      <button type="button" className="secondary" onClick={retry}>
        <RotateCw size={14} />
        重试
      </button>
    </div>
  );
}
