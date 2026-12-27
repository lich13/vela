import { AlertTriangle, RefreshCw } from "lucide-react";

/** What stands in a page's place when its first read failed. */
export default function LoadFailure({
  message,
  retry,
}: {
  message: string;
  retry: () => void;
}) {
  return (
    <div className="empty" role="alert">
      <AlertTriangle size={24} />
      <p>{message}</p>
      <button type="button" className="secondary" onClick={retry}>
        <RefreshCw size={15} />
        重试
      </button>
    </div>
  );
}
