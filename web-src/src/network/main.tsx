import { createRoot } from "react-dom/client";

import "../theme-bridge.css";
import "./network.css";
import { NetworkApp } from "./NetworkApp";

// No StrictMode: the bridge's onMessage has no unsubscribe, so its effect must run once.
const container = document.getElementById("root");
if (container) createRoot(container).render(<NetworkApp />);
