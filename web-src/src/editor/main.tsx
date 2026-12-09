import { createRoot } from 'react-dom/client';
import '../theme-bridge.css';
import './styles.css';
import { App } from './App';

const root = document.getElementById('root')!;

// Surface startup failures instead of leaving the webview blank.
function showFatal(err: unknown) {
  const msg = err instanceof Error ? `${err.message}\n${err.stack ?? ''}` : String(err);
  console.error('[run-config-manager] webview error:', err);
  const pre = document.createElement('pre');
  pre.style.color = 'var(--vscode-errorForeground)';
  pre.style.whiteSpace = 'pre-wrap';
  pre.textContent = `Failed to load view:\n${msg}`;
  root.appendChild(pre);
}
window.addEventListener('error', (e) => showFatal(e.error ?? e.message));
window.addEventListener('unhandledrejection', (e) => showFatal(e.reason));

try {
  createRoot(root).render(<App />);
} catch (err) {
  showFatal(err);
}
