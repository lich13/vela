import type { ReactNode } from "react";
import { useInstance } from "./instance";

/**
 * The bar at the top of a page: its title and the server it shows, if it is
 * one, what the page is of, and what can be done with it at the end. The
 * window is moved by it wherever nothing in it is pressed.
 */
export default function PageBar({
  title,
  children,
  end,
}: {
  title: string;
  children?: ReactNode;
  end?: ReactNode;
}) {
  const { state } = useInstance();
  const server = state.machines.find((m) => m.id === state.active)?.name;
  return (
    <header className="page-bar" data-tauri-drag-region="deep">
      <h1>{title}</h1>
      {server && (
        <span className="tag bar-server" title={server}>
          {server}
        </span>
      )}
      {children}
      {end && <div className="bar-end">{end}</div>}
    </header>
  );
}
