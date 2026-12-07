import { useEffect } from "react";
import { useToasts, type Toast } from "./toast";

function Item({ t }: { t: Toast }) {
  const dismiss = useToasts((s) => s.dismiss);
  useEffect(() => {
    if (t.ttl <= 0) return;
    const h = setTimeout(() => dismiss(t.id), t.ttl);
    return () => clearTimeout(h);
  }, [t, dismiss]);
  return (
    <div className={`kr-toast kr-toast-${t.kind}`} role={t.kind === "error" ? "alert" : "status"}>
      <span>{t.text}</span>
      <button type="button" aria-label="閉じる" onClick={() => dismiss(t.id)}>
        ×
      </button>
    </div>
  );
}

export function ToastHost() {
  const toasts = useToasts((s) => s.toasts);
  return (
    <div className="kr-toasts">
      {toasts.map((t) => (
        <Item key={t.id} t={t} />
      ))}
    </div>
  );
}
