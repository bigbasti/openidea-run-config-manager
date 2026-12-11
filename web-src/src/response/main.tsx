import { createRoot } from "react-dom/client";

import "../theme-bridge.css";
import "./response.css";
import { ResponseApp } from "./ResponseApp";

// No StrictMode: the bridge's onMessage has no unsubscribe, so its effect must run once.
const container = document.getElementById("root");
if (container) createRoot(container).render(<ResponseApp />);
