import { tr } from "./i18n";
/** Stands in for rows that are being read, in the room they will take. */
export default function Skeleton({
  rows = 4,
  label = tr`正在读取…`,
}: {
  rows?: number;
  label?: string;
}) {
  return (
    <div className="group" role="status" aria-label={label}>
      {Array.from({ length: rows }, (_, i) => (
        <div key={i} className="group-row" aria-hidden="true">
          <span className="skeleton" style={{ width: `${34 - (i % 3) * 7}%` }} />
          <span
            className="skeleton"
            style={{ width: "12%", marginLeft: "auto" }}
          />
        </div>
      ))}
    </div>
  );
}
