import { createRoot } from "react-dom/client";

import "./placeholders.css";
import { PlaceholdersApp } from "./PlaceholdersApp";

// No StrictMode: the bridge's onMessage has no unsubscribe, so its effect must run once.
const container = document.getElementById("root");
if (container) createRoot(container).render(<PlaceholdersApp />);
