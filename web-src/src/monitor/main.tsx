import { createRoot } from "react-dom/client";

import "../theme-bridge.css";
import "./monitor.css";
import { MonitorApp } from "./MonitorApp";

// No StrictMode: the bridge's onMessage has no unsubscribe, so its effect must run once.
const container = document.getElementById("root");
if (container) createRoot(container).render(<MonitorApp />);
