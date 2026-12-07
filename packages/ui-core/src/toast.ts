import { create } from "zustand";

export type ToastKind = "info" | "success" | "warn" | "error";

export interface Toast {
  id: number;
  kind: ToastKind;
  text: string;
  /** 自動で消えるまでの時間（ms）。0 なら手動で閉じる。 */
  ttl: number;
}

interface ToastState {
  toasts: Toast[];
  push: (kind: ToastKind, text: string, ttl?: number) => number;
  dismiss: (id: number) => void;
}

let seq = 0;

/** 操作エラーはトースト（02章 §7）。同時表示は最大5件。 */
export const useToasts = create<ToastState>((set) => ({
  toasts: [],
  push: (kind, text, ttl) => {
    const id = ++seq;
    const t: Toast = { id, kind, text, ttl: ttl ?? (kind === "error" ? 0 : 4000) };
    set((s) => ({ toasts: [...s.toasts, t].slice(-5) }));
    return id;
  },
  dismiss: (id) => set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) })),
}));

export const toast = {
  info: (t: string) => useToasts.getState().push("info", t),
  success: (t: string) => useToasts.getState().push("success", t),
  warn: (t: string) => useToasts.getState().push("warn", t),
  error: (t: string) => useToasts.getState().push("error", t),
};
