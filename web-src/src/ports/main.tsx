import { createRoot } from "react-dom/client";

import "./ports.css";
import { PortsView } from "./PortsView";

// No StrictMode: the bridge's onMessage has no unsubscribe, so its effect must run once.
const container = document.getElementById("root");
if (container) createRoot(container).render(<PortsView />);
