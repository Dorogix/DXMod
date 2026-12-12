import { Component, type ErrorInfo, type ReactNode } from "react";

interface Props {
  children: ReactNode;
}

interface State {
  error: Error | null;
}

/**
 * Last line of defence for the UI: if a component throws while rendering, show a calm message
 * with a reload button instead of a blank window. The Rust core keeps running either way
 * (a running game, Root cleanup and VFS are not affected by the webview).
 */
export class ErrorBoundary extends Component<Props, State> {
  state: State = { error: null };

  static getDerivedStateFromError(error: Error): State {
    return { error };
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    console.error("DXMod UI crashed:", error, info.componentStack);
  }

  render() {
    const { error } = this.state;
    if (!error) return this.props.children;
    return (
      <div
        role="alert"
        style={{
          position: "fixed",
          inset: 0,
          display: "grid",
          placeItems: "center",
          background: "#0B0B0E",
          color: "#E8E2EC",
          font: "15px/1.5 system-ui, sans-serif",
          padding: 24,
        }}
      >
        <div
          style={{
            maxWidth: 560,
            background: "#1B1A21",
            border: "1px solid #4F4956",
            borderTop: "2px solid #942D43",
            borderRadius: 10,
            padding: "24px 28px",
            boxShadow: "0 18px 50px rgba(0,0,0,.55)",
          }}
        >
          <div style={{ fontSize: 20, marginBottom: 8 }}>✦ Интерфейс DXMod споткнулся</div>
          <div style={{ color: "#B1A1B3", marginBottom: 14 }}>
            Ядро продолжает работать: запущенная игра, VFS и уборка временных файлов не затронуты.
            Перезагрузите интерфейс, чтобы продолжить.
          </div>
          <pre
            style={{
              whiteSpace: "pre-wrap",
              wordBreak: "break-word",
              background: "#0F0E13",
              border: "1px solid #383540",
              borderRadius: 6,
              padding: "10px 12px",
              fontSize: 13,
              color: "#D0B4C1",
              maxHeight: 160,
              overflow: "auto",
              margin: "0 0 16px",
            }}
          >
            {error.message}
          </pre>
          <button
            type="button"
            onClick={() => window.location.reload()}
            style={{
              background: "#28252D",
              color: "#E8E2EC",
              border: "1px solid #7E7884",
              borderRadius: 6,
              padding: "8px 18px",
              font: "inherit",
              cursor: "pointer",
            }}
          >
            Перезагрузить интерфейс
          </button>
        </div>
      </div>
    );
  }
}
