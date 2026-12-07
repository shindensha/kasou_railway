// Rust 側の ApiError（02章 §4.2、NFR-006）と同じ形。
export interface ApiError {
  code: string;
  message_ja: string;
  detail?: string | null;
  entity_ids: string[];
}

export function isApiError(e: unknown): e is ApiError {
  return (
    typeof e === "object" &&
    e !== null &&
    typeof (e as ApiError).code === "string" &&
    typeof (e as ApiError).message_ja === "string"
  );
}

/** どんな失敗も ApiError の形にそろえる（Tauri の invoke は文字列や Error を投げることもある）。 */
export function toApiError(e: unknown): ApiError {
  if (isApiError(e)) return { ...e, entity_ids: e.entity_ids ?? [] };
  if (e instanceof Error) return { code: "E-UI-001", message_ja: "操作に失敗しました", detail: e.message, entity_ids: [] };
  if (typeof e === "string") return { code: "E-UI-001", message_ja: "操作に失敗しました", detail: e, entity_ids: [] };
  return { code: "E-UI-001", message_ja: "操作に失敗しました", detail: JSON.stringify(e) ?? null, entity_ids: [] };
}

export type InvokeFn = <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;

/** invoke を包み、失敗を必ず ApiError として投げ直す。 */
export async function call<T>(invoke: InvokeFn, cmd: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(cmd, args);
  } catch (e) {
    throw toApiError(e);
  }
}

export function formatApiError(e: ApiError): string {
  return `${e.message_ja}（${e.code}）`;
}
