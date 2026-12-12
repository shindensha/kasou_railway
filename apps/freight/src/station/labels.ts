// 駅の表示用の名前（Rust の rail-station と同じ表現）。
// trace: T-201, T-204, FT-003

export const STATION_KINDS: [string, string][] = [
  ["passenger", "旅客駅"],
  ["freight", "貨物駅"],
  ["signalbox", "信号場"],
  ["junction", "分岐点"],
  ["depot", "車両基地"],
  ["yard", "操車場"],
  ["siding", "引き込み線"],
  ["container_terminal", "コンテナ駅"],
];

export const TRACK_CLASSES: [string, string][] = [
  ["main", "本線"],
  ["submain", "副本線"],
  ["siding", "側線"],
  ["depot", "車両基地"],
];

/** 線路の用途。freight は CR-02 で追加した貨物の用途 */
export const TRACK_USES: { code: string; label: string; freight: boolean }[] = [
  { code: "through", label: "通過線", freight: false },
  { code: "refuge", label: "待避線", freight: false },
  { code: "turnback", label: "折返し線", freight: false },
  { code: "depot_access", label: "入出庫線", freight: false },
  { code: "stabling", label: "留置線", freight: false },
  { code: "arrival_departure", label: "着発線", freight: true },
  { code: "classification", label: "仕訳線", freight: true },
  { code: "departure", label: "出発線", freight: true },
  { code: "headshunt", label: "引上線", freight: true },
  { code: "loading", label: "荷役線", freight: true },
  { code: "container_platform", label: "コンテナホーム", freight: true },
  { code: "runaround", label: "機回し線", freight: true },
  { code: "hump", label: "ハンプ", freight: true },
];

export const useLabel = (code: string) => TRACK_USES.find((u) => u.code === code)?.label ?? code;
export const classLabel = (code: string) => TRACK_CLASSES.find(([c]) => c === code)?.[1] ?? code;

/** 線路の表示名（番線名、なければ「線路 N」） */
export function trackName(t: { id: number; number: string }): string {
  return t.number.trim() !== "" ? t.number : `線路 ${t.id}`;
}
