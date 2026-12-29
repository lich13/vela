import type { ReactNode } from "react";

/**
 * The bar at the top of a page: its title, what the page is of, and what can
 * be done with it at the end. The window is moved by it wherever nothing in
 * it is pressed.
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
  return (
    <header className="page-bar" data-tauri-drag-region="deep">
      <h1>{title}</h1>
      {children}
      {end && <div className="bar-end">{end}</div>}
    </header>
  );
}
