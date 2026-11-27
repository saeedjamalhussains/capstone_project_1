import { StrictMode, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import "./app.css";

/** Renders a page's root component; both panels start the same way. */
export function mount(app: ReactNode) {
  createRoot(document.getElementById("root")!).render(<StrictMode>{app}</StrictMode>);
}
