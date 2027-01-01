// 荷役区間・コンテナホーム・集配圏を地図に描く形にする（FT-401）。
// trace: FT-401
import type { FacilityLine, FacilityView } from "../ipc";
import type { FacilitiesGeoJson } from "../map/MapView";

/** 直線距離から道路距離への迂回係数（facility.rs の DETOUR と同じ） */
const DETOUR = 1.3;

/** 中心 `c` から `km` の円（経度・緯度） */
export function circle(c: [number, number], km: number): [number, number][] {
  const dLat = km / 110.94;
  const dLon = km / (111.32 * Math.cos((c[1] * Math.PI) / 180));
  return Array.from({ length: 73 }, (_, i) => {
    const a = (i * Math.PI) / 36;
    return [c[0] + dLon * Math.cos(a), c[1] + dLat * Math.sin(a)];
  });
}

export function facilitiesGeoJson(
  lines: FacilityLine[],
  station: { area: [number, number][] } | null,
  view: FacilityView | null,
  showCatchment: boolean,
): FacilitiesGeoJson {
  const features: FacilitiesGeoJson["features"] = lines
    .filter((l) => l.coords.length >= 2)
    .map((l) => ({
      type: "Feature",
      properties: { kind: l.kind, name: l.name },
      geometry: { type: "LineString", coordinates: l.coords },
    }));
  if (showCatchment && view && view.docks.length > 0 && station && station.area.length > 0) {
    const n = station.area.length;
    const c = station.area.reduce<[number, number]>(
      (a, p) => [a[0] + p[0] / n, a[1] + p[1] / n],
      [0, 0],
    );
    features.push({
      type: "Feature",
      properties: { kind: "catchment", name: "集配圏" },
      geometry: { type: "Polygon", coordinates: [circle(c, view.catchment_km / DETOUR)] },
    });
  }
  return { type: "FeatureCollection", features };
}
