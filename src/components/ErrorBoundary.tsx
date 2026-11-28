import React from 'react';
import { RefreshCw, FileWarning } from 'lucide-react';
import { appendLog } from '../lib/storage';

/** Session flag App reads at startup to skip mounting the editor. */
export const SKIP_EDITOR_FLAG = 'folio_skip_editor';

interface ErrorBoundaryProps {
  children: React.ReactNode;
  /**
   * Flush pending work (editor save + settings) before a reload, so
   * "Save & reload" cannot lose the last keystrokes the crash
   * interrupted. App passes its close-time flush.
   */
  onFlush?: () => void | Promise<void>;
}

interface ErrorBoundaryState {
  error: string | null;
}

export class ErrorBoundary extends React.Component<ErrorBoundaryProps, ErrorBoundaryState> {
  state: ErrorBoundaryState = { error: null };

  static getDerivedStateFromError(err: Error): ErrorBoundaryState {
    return { error: err.message || String(err) };
  }

  componentDidCatch(err: Error) {
    console.error('Folio render error:', err);
    // Into folio.log as well (C6) — a crash the user only describes
    // later is otherwise unrecoverable guesswork.
    void appendLog(`render error: ${err.message || String(err)}`);
  }

  private handleSaveAndReload = async () => {
    try {
      await this.props.onFlush?.();
    } catch {
      // A failed flush must not trap the user on the error screen.
    }
    window.location.reload();
  };

  private handleOpenWithoutEditor = () => {
    // Session-scoped: the next cold start tries the editor again.
    try {
      sessionStorage.setItem(SKIP_EDITOR_FLAG, '1');
    } catch {
      // Private-mode storage failure: reload anyway; the flag is a
      // recovery aid, not a requirement.
    }
    window.location.reload();
  };

  render() {
    if (this.state.error) {
      return (
        <div className="w-screen h-screen flex items-center justify-center p-6 theme-bg">
          <div className="glass-panel max-w-md w-full p-6 text-center animate-modal-in">
            <h1 className="text-sm font-bold theme-text">Folio hit a problem</h1>
            <p className="text-xs theme-muted mt-2 leading-relaxed">
              Something unexpected happened. Your notes are stored as plain text files next to
              the app — reloading will not lose them.
            </p>
            <p className="text-[11px] theme-danger mt-2 font-mono break-all">{this.state.error}</p>
            <div className="mt-4 flex flex-wrap items-center justify-center gap-2">
              <button
                onClick={() => void this.handleSaveAndReload()}
                className="px-4 py-2 rounded-xl btn-accent text-xs font-semibold inline-flex items-center gap-2"
              >
                <RefreshCw className="w-3.5 h-3.5" />
                Save &amp; reload
              </button>
              <button
                onClick={this.handleOpenWithoutEditor}
                className="px-4 py-2 rounded-xl btn-ghost text-xs font-semibold inline-flex items-center gap-2"
              >
                <FileWarning className="w-3.5 h-3.5" />
                Open without the editor
              </button>
            </div>
          </div>
        </div>
      );
    }
    return this.props.children;
  }
}
