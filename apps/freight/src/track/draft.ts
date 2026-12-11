// 線形の下書き（IP の並び）の状態。保存はしない（T-105 の前半。確定と Undo は後半・T-111）。
// trace: T-105

export interface DraftIp {
  lon: number;
  lat: number;
  /** 手動の半径 [m]。null なら自動 */
  radius_m: number | null;
  transition: boolean;
}

export type DraftAction =
  | { type: "add"; lon: number; lat: number }
  | { type: "remove"; index: number }
  | { type: "move"; index: number; lon: number; lat: number }
  | { type: "setRadius"; index: number; radius: number | null }
  | { type: "setTransition"; index: number; on: boolean }
  | { type: "clear" }
  | { type: "replace"; ips: readonly DraftIp[] };

/** IP の上限（Rust 側の上限と同じ）。 */
export const MAX_IPS = 500;

export function draftReducer(s: readonly DraftIp[], a: DraftAction): DraftIp[] {
  switch (a.type) {
    case "add":
      if (s.length >= MAX_IPS || !Number.isFinite(a.lon) || !Number.isFinite(a.lat)) return [...s];
      return [...s, { lon: a.lon, lat: a.lat, radius_m: null, transition: true }];
    case "remove":
      return s.filter((_, i) => i !== a.index);
    case "move":
      if (!Number.isFinite(a.lon) || !Number.isFinite(a.lat)) return [...s];
      return s.map((p, i) => (i === a.index ? { ...p, lon: a.lon, lat: a.lat } : p));
    case "setRadius": {
      const r = a.radius;
      if (r !== null && !(Number.isFinite(r) && r > 0)) return [...s];
      return s.map((p, i) => (i === a.index ? { ...p, radius_m: r } : p));
    }
    case "setTransition":
      return s.map((p, i) => (i === a.index ? { ...p, transition: a.on } : p));
    case "clear":
      return [];
    case "replace":
      return a.ips
        .filter((p) => Number.isFinite(p.lon) && Number.isFinite(p.lat))
        .slice(0, MAX_IPS)
        .map((p) => ({ ...p }));
  }
}

/** 入力欄の文字列を半径に直す。空欄は自動（null）、読めなければ undefined。 */
export function parseRadius(text: string): number | null | undefined {
  const t = text.trim().replace(/[０-９．]/g, (c) => String.fromCharCode(c.charCodeAt(0) - 0xfee0));
  if (t === "") return null;
  const v = Number(t);
  return Number.isFinite(v) && v > 0 ? v : undefined;
}

/** 地図に重ねる GeoJSON（線形と IP）。 */
export function overlayGeoJson(ips: readonly DraftIp[], line: readonly [number, number][]) {
  return {
    line: {
      type: "FeatureCollection" as const,
      features:
        line.length >= 2
          ? [
              {
                type: "Feature" as const,
                properties: {},
                geometry: {
                  type: "LineString" as const,
                  coordinates: line.map((p) => [...p]),
                },
              },
            ]
          : [],
    },
    ips: {
      type: "FeatureCollection" as const,
      features: ips.map((p, i) => ({
        type: "Feature" as const,
        properties: { n: i + 1 },
        geometry: { type: "Point" as const, coordinates: [p.lon, p.lat] },
      })),
    },
    // IP を結ぶ補助線（接線）
    tangents: {
      type: "FeatureCollection" as const,
      features:
        ips.length >= 2
          ? [
              {
                type: "Feature" as const,
                properties: {},
                geometry: {
                  type: "LineString" as const,
                  coordinates: ips.map((p) => [p.lon, p.lat]),
                },
              },
            ]
          : [],
    },
  };
}

/** 確定した線路網の GeoJSON（地図用、T-111）。並行線は parallel=true、選んでいる線路は selected=true。 */
export function networkGeoJson(
  segments: readonly {
    id: number;
    parallel: boolean;
    line: readonly [number, number][];
    color?: string | null;
  }[],
  selected: number | null = null,
) {
  return {
    type: "FeatureCollection" as const,
    features: segments
      .filter((s) => s.line.length >= 2)
      .map((s) => ({
        type: "Feature" as const,
        properties: {
          id: s.id,
          parallel: s.parallel,
          color: s.color ?? "#1f4e79",
          selected: s.id === selected,
        },
        geometry: {
          type: "LineString" as const,
          coordinates: s.line.map((p) => [...p]),
        },
      })),
  };
}

/** 分岐器・平面交差の印の GeoJSON。 */
export function nodesGeoJson(
  nodes: readonly {
    id: number;
    kind: string;
    lon: number;
    lat: number;
    number: number | null;
  }[],
) {
  return {
    type: "FeatureCollection" as const,
    features: nodes.map((n) => ({
      type: "Feature" as const,
      properties: {
        id: n.id,
        kind: n.kind,
        label: n.kind === "switch" ? `${n.number ?? 10}番` : "交差",
      },
      geometry: { type: "Point" as const, coordinates: [n.lon, n.lat] },
    })),
  };
}

/** ルート候補の色（地図と比較表で同じ）。 */
export const CANDIDATE_COLORS: Record<string, string> = {
  shortest: "#e67e22",
  gentle: "#27ae60",
  balanced: "#8e44ad",
  cost: "#16a085",
};

/** ルート候補の GeoJSON（地図用、T-113）。 */
export function candidatesGeoJson(
  cands: readonly { key: string; line: readonly [number, number][] }[],
  selected: string | null,
) {
  return {
    type: "FeatureCollection" as const,
    features: cands
      .filter((c) => c.line.length >= 2)
      .map((c) => ({
        type: "Feature" as const,
        properties: {
          key: c.key,
          color: CANDIDATE_COLORS[c.key] ?? "#555",
          selected: c.key === selected,
        },
        geometry: {
          type: "LineString" as const,
          coordinates: c.line.map((p) => [...p]),
        },
      })),
  };
}
