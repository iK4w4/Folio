import { createRoot } from 'react-dom/client';
import { StrictMode } from 'react';
import App from './App.tsx';
import { appendLog } from './lib/storage';
import './index.css';

// Global error handlers (Revamp3 C6): anything that escapes React —
// a stray throw in an event handler, an unhandled rejection from a
// fire-and-forget promise — lands in folio.log next to the exe, so a
// problem the user only describes later leaves a trace. Deduped by
// message and throttled to ~1 line/second: an error loop must not
// flood the log (or the IPC channel) either.
const recentLogLines = new Map<string, number>();
let lastLogAt = 0;
function forwardToLog(line: string): void {
  const now = Date.now();
  if (now - lastLogAt < 1000) return;
  const seenAt = recentLogLines.get(line);
  if (seenAt !== undefined && now - seenAt < 10_000) return;
  recentLogLines.set(line, now);
  if (recentLogLines.size > 50) recentLogLines.clear();
  lastLogAt = now;
  void appendLog(line);
}

window.addEventListener('error', (event) => {
  const message = event.message || 'unknown error';
  forwardToLog(`window.onerror: ${message}`);
});
window.addEventListener('unhandledrejection', (event) => {
  const reason: unknown = event.reason;
  const message =
    reason instanceof Error ? reason.message : typeof reason === 'string' ? reason : 'unknown rejection';
  forwardToLog(`unhandledrejection: ${message}`);
});

const rootEl = document.getElementById('root');
if (rootEl) {
  createRoot(rootEl).render(
    <StrictMode>
      <App />
    </StrictMode>
  );
}
