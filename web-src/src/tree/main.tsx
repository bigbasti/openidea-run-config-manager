import { createRoot } from "react-dom/client";

import "../theme-bridge.css";
import "./tree.css";
import { TreeView } from "./TreeView";

// No StrictMode: the bridge's onMessage has no unsubscribe, so its effect must run once.
const container = document.getElementById("root");
if (container) createRoot(container).render(<TreeView />);
