import { tr } from "./i18n";
import { AlertTriangle, CloudOff, RefreshCw } from "lucide-react";
import { useInstance } from "./instance";

/**
 * What stands in a page's place when its first read failed. While the server
 * shown does not answer, the window says so and why over the page, and
 * everything is read again by itself once it does.
 */
export default function LoadFailure({
  message,
  retry,
}: {
  message: string;
  retry: () => void;
}) {
  const { state } = useInstance();
  if (state.connection.status === "offline")
    return (
      <div className="empty">
        <CloudOff size={24} />
        <p>{tr`重新连上后会自动读取`}</p>
      </div>
    );
  return (
    <div className="empty" role="alert">
      <AlertTriangle size={24} />
      <p>{message}</p>
      <button type="button" className="secondary" onClick={retry}>
        <RefreshCw size={15} />
        {tr`重试`}
      </button>
    </div>
  );
}
