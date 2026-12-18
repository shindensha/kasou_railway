// 下絵の表示と採用（FT-207・FT-208・FT-210、F03 §3.1・§3.2・§3.5）。
// 下絵は地図に見えている範囲だけを読み、薄い輪郭で描く（候補がある下絵は種類の色で縁取り、採用済みは点線）。
// 下絵を押すと採用パネル：面積・候補（種類の名前。社名は出さない）・能力・名前 →
//   [採用] [分割して採用]（地図に線を引いて切る）[トリミング]（頂点を動かして縮める）[内側の区画を個別に採用]
// 範囲を描くと、その中の下絵の一覧（含める・種類）を確かめてまとめて採用できる。
// trace: FT-207, FT-208, FT-210
import { useEffect, useMemo, useRef, useState } from "react";
import { formatApiError, toast, type ApiError } from "@kasou/ui-core";
import {
  api,
  type AdoptInput,
  type BulkCandidate,
  type RecipeChoice,
  type SitesView,
  type SplitPart,
  type UnderlayItem,
} from "../ipc";
import type { MapViewProps, MapViewRange, UnderlayGeoJson } from "../map/MapView";
import { fmtArea, fmtT, polygonArea } from "./geom";

type Mode =
  | { kind: "knife"; target: number; pts: [number, number][] }
  | { kind: "trim"; pts: [number, number][] }
  | { kind: "range"; pts: [number, number][] };

const STRENGTH = ["", "弱い", "強い", "タグ"];

function parseFinite(v: string): number | null {
  const trimmed = v.replace(/,/g, "").trim();
  if (trimmed === "") return null;
  const n = Number(trimmed);
  return Number.isFinite(n) ? n : null;
}

export function underlayGeoJson(
  items: readonly UnderlayItem[],
  selected: number | null,
  parts: readonly { polygon: [number, number][] }[],
): UnderlayGeoJson {
  // 大きい順に描く（入れ子の内側が上に来て、押すと内側が選べる）
  const sorted = [...items].sort((a, b) => b.area_m2 - a.area_m2);
  const ring = (p: [number, number][]) => [[...p, p[0]!]];
  return {
    type: "FeatureCollection",
    features: [
      ...sorted.map((u) => ({
        type: "Feature" as const,
        properties: {
          id: u.id,
          kind: u.hints[0]?.kind ?? "",
          adopted: u.adopted_site !== null,
          selected: u.id === selected,
          part: false,
        },
        geometry: { type: "Polygon" as const, coordinates: ring(u.polygon) },
      })),
      ...parts.map((p, i) => ({
        type: "Feature" as const,
        properties: { id: -(i + 1), kind: "", adopted: false, selected: false, part: true },
        geometry: { type: "Polygon" as const, coordinates: ring(p.polygon) },
      })),
    ],
  };
}

function RecipePick({
  recipes,
  value,
  onChange,
  label,
}: {
  recipes: RecipeChoice[];
  value: string;
  onChange: (v: string) => void;
  label: string;
}) {
  return (
    <select aria-label={label} value={value} onChange={(e) => onChange(e.target.value)}>
      {recipes
        .filter((r) => r.kind !== "city")
        .map((r) => (
          <option key={r.id} value={r.id}>
            {r.name}
          </option>
        ))}
    </select>
  );
}

export function useUnderlayTools({
  active,
  hasProject,
  recipes,
  rev,
  onAdopted,
  onSelect,
}: {
  active: boolean;
  hasProject: boolean;
  recipes: RecipeChoice[];
  rev: number;
  /** 採用した後の一覧（拠点を選び直す） */
  onAdopted: (v: SitesView) => void;
  /** 下絵を選んだ（拠点・港の選択を外す） */
  onSelect: () => void;
}) {
  const [range, setRange] = useState<MapViewRange | null>(null);
  const [items, setItems] = useState<UnderlayItem[]>([]);
  const [missing, setMissing] = useState(false);
  const [truncated, setTruncated] = useState(false);
  const [selId, setSelId] = useState<number | null>(null);
  const [mode, setMode] = useState<Mode | null>(null);
  // 切った区画（null はまだ切っていない）。区画ごとの種類
  const [parts, setParts] = useState<(SplitPart & { recipe: string })[] | null>(null);
  const [recipe, setRecipe] = useState("");
  const [name, setName] = useState("");
  const [factor, setFactor] = useState("1");
  const [trimmed, setTrimmed] = useState<[number, number][] | null>(null);
  const [bulk, setBulk] = useState<(BulkCandidate & { recipe: string | null })[] | null>(null);
  const [busy, setBusy] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);

  // 見えている範囲の下絵（動かし終わりから 250 ms 後）
  useEffect(() => {
    if (!active || !hasProject || !range) return;
    if (timer.current) clearTimeout(timer.current);
    let alive = true;
    timer.current = setTimeout(() => {
      api.underlayQuery(range).then(
        (v) => {
          if (!alive) return;
          setItems(v.items);
          setMissing(v.missing);
          setTruncated(v.truncated);
        },
        (e: ApiError) => toast.error(formatApiError(e)),
      );
    }, 250);
    return () => {
      alive = false;
      if (timer.current) clearTimeout(timer.current);
    };
  }, [active, hasProject, range, rev]);
  useEffect(() => {
    if (!hasProject) {
      setItems([]);
      setSelId(null);
      setMode(null);
      setParts(null);
      setBulk(null);
    }
  }, [hasProject]);

  const sel = items.find((u) => u.id === selId) ?? null;
  const reset = () => {
    setMode(null);
    setParts(null);
    setTrimmed(null);
  };
  const select = (id: number | null) => {
    setSelId(id);
    reset();
    const u = items.find((x) => x.id === id);
    setRecipe(u?.hints[0]?.recipe ?? recipes.find((r) => r.kind !== "city")?.id ?? "");
    setName("");
    setFactor("1");
    if (id !== null) onSelect();
  };

  const adopt = async (list: AdoptInput[], done: string) => {
    setBusy(true);
    try {
      const v = await api.siteEdit({ op: "adopt", items: list });
      onAdopted(v);
      toast.success(done);
      setSelId(null);
      reset();
      setBulk(null);
      return true;
    } catch (x) {
      toast.error(formatApiError(x as ApiError));
      return false;
    } finally {
      setBusy(false);
    }
  };

  const cut = async () => {
    if (!sel || mode?.kind !== "knife" || busy) return;
    const target = mode.target < 0 ? sel.polygon : parts?.[mode.target]?.polygon;
    if (!target) return;
    setBusy(true);
    try {
      const [a, b] = await api.underlaySplit(sel.id, target, mode.pts);
      const r = mode.target < 0 ? recipe : (parts?.[mode.target]?.recipe ?? recipe);
      const rest = (parts ?? []).filter((_, i) => i !== mode.target);
      setParts([...(mode.target < 0 ? [] : rest), { ...a, recipe: r }, { ...b, recipe: r }]);
      setMode(null);
    } catch (x) {
      toast.error(formatApiError(x as ApiError));
    } finally {
      setBusy(false);
    }
  };

  const ck = recipes.find((r) => r.id === recipe)?.capacity_t_m2_day ?? 0;
  const fNum = parseFinite(factor);
  const fPreview = fNum !== null && fNum > 0 ? fNum : null;
  const factorToSend = fNum ?? 0;
  const areaNow = trimmed
    ? sel
      ? sel.area_m2 * (polygonArea(trimmed) / polygonArea(sel.polygon))
      : 0
    : (sel?.area_m2 ?? 0);
  const geo = useMemo(
    () => underlayGeoJson(items, selId, parts ?? (trimmed ? [{ polygon: trimmed }] : [])),
    [items, selId, parts, trimmed],
  );

  const map: Partial<MapViewProps> = !active
    ? {}
    : mode?.kind === "knife" || mode?.kind === "range"
      ? {
          underlay: geo,
          onViewChange: setRange,
          ipMarkers: mode.pts.map(([lon, lat]) => ({ lon, lat, locked: false })),
          onIpDrag: (i, lon, lat) =>
            setMode((m) =>
              m && m.kind !== "trim"
                ? {
                    ...m,
                    pts: m.pts.map((p, j) => (j === i ? ([lon, lat] as [number, number]) : p)),
                  }
                : m,
            ),
          onMapClick: (lon, lat) =>
            setMode((m) => (m && m.kind !== "trim" ? { ...m, pts: [...m.pts, [lon, lat]] } : m)),
        }
      : mode?.kind === "trim"
        ? {
            underlay: geo,
            onViewChange: setRange,
            ipMarkers: mode.pts.map(([lon, lat]) => ({ lon, lat, locked: false })),
            onIpDrag: (i, lon, lat) => {
              const pts = mode.pts.map((p, j) => (j === i ? ([lon, lat] as [number, number]) : p));
              setMode({ kind: "trim", pts });
              setTrimmed(pts);
            },
          }
        : {
            underlay: geo,
            onUnderlayClick: (id) => select(id),
            onViewChange: setRange,
          };

  const busyAll = busy || !hasProject;
  const adoptChildren = async () => {
    if (!sel || busyAll) return;
    const missingIds = sel.children.filter((id) => !items.some((u) => u.id === id));
    let fetched: UnderlayItem[] = [];
    if (missingIds.length > 0) {
      setBusy(true);
      try {
        fetched = await api.underlayGet(missingIds);
      } catch (x) {
        toast.error(formatApiError(x as ApiError));
        return;
      } finally {
        setBusy(false);
      }
    }
    const all = [...items, ...fetched];
    const kids = sel.children
      .map((id) => all.find((u) => u.id === id))
      .filter((u): u is UnderlayItem => u !== undefined && u.adopted_site === null);
    const list = kids
      .map((u) => ({
        underlay: u.id,
        recipe: u.hints[0]?.recipe ?? recipe,
        capacity_factor: factorToSend,
      }))
      .filter((x) => x.recipe);
    if (list.length === 0) {
      toast.info("内側の区画はすべて採用済みです");
      return;
    }
    await adopt(list, `内側の区画 ${list.length} か所を採用しました`);
  };
  const adoptPanel = sel ? (
    <section className="kr-track" aria-label="下絵の採用" data-testid="underlay-adopt">
      <h2>
        下絵の採用<span className="kr-small">（{sel.category_label}）</span>
      </h2>
      <dl className="kv">
        <dt>面積</dt>
        <dd data-testid="underlay-area">{fmtArea(trimmed ? areaNow : sel.area_m2)}</dd>
        <dt>候補</dt>
        <dd data-testid="underlay-hints">
          {sel.hints.length === 0
            ? "なし（一覧から選んでください）"
            : sel.hints
                .map((h, i) => `${"①②③"[i]} ${h.name}（${STRENGTH[h.strength] ?? ""}）`)
                .join("　")}
        </dd>
        <dt>能力</dt>
        <dd data-testid="underlay-capacity">
          {ck > 0 && fPreview !== null
            ? `${fmtT(areaNow * ck * fPreview)} t/日（面積 × ${ck} × 倍率 ${fPreview}）`
            : "―"}
        </dd>
      </dl>
      {sel.complex ? (
        <p className="kr-small">
          穴がある・いくつかの部分に分かれた輪郭です。採用すると外周の形になります（面積は下絵のまま）。
        </p>
      ) : null}
      {sel.adopted_site !== null ? <p className="kr-warn">この下絵はもう採用しています。</p> : null}
      <p className="kr-small">
        下絵には工場の名称・社名を収録していません。名前は種類と番号で付けます。
      </p>
      <div className="kr-form">
        <label>
          種類
          <RecipePick recipes={recipes} value={recipe} onChange={setRecipe} label="採用する種類" />
        </label>
        <label>
          名前
          <input
            aria-label="採用する名前"
            placeholder="（種類名＋番号）"
            value={name}
            onChange={(e) => setName(e.target.value)}
          />
        </label>
        <label>
          倍率
          <input
            aria-label="採用する倍率"
            className="kr-radius"
            value={factor}
            onChange={(e) => setFactor(e.target.value)}
          />
        </label>
      </div>
      {parts ? (
        <>
          <table className="kr-table" aria-label="切った区画" data-testid="underlay-parts">
            <thead>
              <tr>
                <th>区画</th>
                <th>面積</th>
                <th>種類</th>
                <th />
              </tr>
            </thead>
            <tbody>
              {parts.map((p, i) => (
                <tr key={i}>
                  <td>{i + 1}</td>
                  <td>{fmtArea(p.area_m2)}</td>
                  <td>
                    <RecipePick
                      recipes={recipes}
                      value={p.recipe}
                      label={`区画${i + 1}の種類`}
                      onChange={(v) =>
                        setParts(parts.map((q, j) => (j === i ? { ...q, recipe: v } : q)))
                      }
                    />
                  </td>
                  <td>
                    <button
                      type="button"
                      onClick={() => setMode({ kind: "knife", target: i, pts: [] })}
                    >
                      さらに切る
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          <p className="kr-small" data-testid="underlay-parts-total">
            区画の面積の合計：{fmtArea(parts.reduce((a, p) => a + p.area_m2, 0))}（下絵{" "}
            {fmtArea(sel.area_m2)}）
          </p>
        </>
      ) : null}
      {mode?.kind === "knife" ? (
        <p className="kr-small" data-testid="underlay-knife">
          地図をクリックして切る線を引きます（{mode.pts.length}{" "}
          点）。形の外から外へ、境界を2回横切るように。
        </p>
      ) : null}
      {mode?.kind === "trim" ? <p className="kr-small">頂点をドラッグして形を縮めます。</p> : null}
      <div className="kr-row kr-wrap">
        {mode?.kind === "knife" ? (
          <>
            <button
              type="button"
              disabled={busyAll || mode.pts.length < 2}
              onClick={() => void cut()}
            >
              切る
            </button>
            <button type="button" onClick={() => setMode(null)}>
              線をやめる
            </button>
          </>
        ) : parts ? (
          <>
            <button
              type="button"
              disabled={busyAll}
              onClick={() =>
                void adopt(
                  parts.map((p) => ({
                    underlay: sel.id,
                    recipe: p.recipe,
                    polygon: p.polygon,
                    capacity_factor: factorToSend,
                  })),
                  `${parts.length} か所を採用しました`,
                )
              }
            >
              区画ごとに採用
            </button>
            <button type="button" onClick={() => setParts(null)}>
              切るのをやめる
            </button>
          </>
        ) : (
          <>
            <button
              type="button"
              disabled={busyAll || !recipe}
              onClick={() =>
                void adopt(
                  [
                    {
                      underlay: sel.id,
                      recipe,
                      name,
                      polygon: trimmed,
                      capacity_factor: factorToSend,
                    },
                  ],
                  "下絵を採用しました",
                )
              }
            >
              {trimmed ? "縮めた形で採用" : "採用"}
            </button>
            <button
              type="button"
              disabled={busyAll}
              onClick={() => setMode({ kind: "knife", target: -1, pts: [] })}
            >
              分割して採用
            </button>
            {mode?.kind === "trim" ? (
              <button
                type="button"
                onClick={() => {
                  setMode(null);
                  setTrimmed(null);
                }}
              >
                トリミングをやめる
              </button>
            ) : (
              <button
                type="button"
                disabled={busyAll}
                onClick={() => setMode({ kind: "trim", pts: sel.polygon })}
              >
                トリミング
              </button>
            )}
            {sel.children.length > 0 ? (
              <button type="button" disabled={busyAll} onClick={() => void adoptChildren()}>
                内側の区画を個別に採用（{sel.children.length}）
              </button>
            ) : null}
          </>
        )}
        <button type="button" onClick={() => select(null)}>
          キャンセル
        </button>
      </div>
    </section>
  ) : null;

  const bulkPanel = (
    <section className="kr-track" aria-label="範囲を指定して採用">
      <h2>範囲を指定して採用</h2>
      {missing ? (
        <p className="kr-muted">下絵データがありません（手描きで置けます）。</p>
      ) : mode?.kind === "range" ? (
        <>
          <p className="kr-small" data-testid="underlay-range">
            地図をクリックして範囲を描きます（{mode.pts.length} 点）。
          </p>
          <div className="kr-row">
            <button
              type="button"
              disabled={busyAll || mode.pts.length < 3}
              onClick={() => {
                setBusy(true);
                void api
                  .underlayBulk(mode.pts)
                  .then(
                    (c) => {
                      setBulk(c);
                      setMode(null);
                    },
                    (e: ApiError) => toast.error(formatApiError(e)),
                  )
                  .finally(() => setBusy(false));
              }}
            >
              候補を一覧にする
            </button>
            <button type="button" onClick={() => setMode(null)}>
              やめる
            </button>
          </div>
        </>
      ) : (
        <button
          type="button"
          disabled={busyAll}
          onClick={() => {
            setSelId(null);
            setParts(null);
            setTrimmed(null);
            setBulk(null);
            setMode({ kind: "range", pts: [] });
          }}
        >
          範囲を描く
        </button>
      )}
      {truncated ? (
        <p className="kr-small">下絵が多いので一部だけ表示しています。拡大してください。</p>
      ) : null}
      {bulk ? (
        <>
          <table className="kr-table" aria-label="範囲の下絵" data-testid="underlay-bulk">
            <thead>
              <tr>
                <th>含める</th>
                <th>面積</th>
                <th>種類</th>
                <th>候補の強さ</th>
                <th>注意</th>
              </tr>
            </thead>
            <tbody>
              {bulk.map((c, i) => (
                <tr key={c.id}>
                  <td>
                    <input
                      type="checkbox"
                      aria-label={`下絵${i + 1}を含める`}
                      checked={c.include}
                      disabled={c.adopted_site !== null}
                      onChange={() =>
                        setBulk(bulk.map((x, j) => (j === i ? { ...x, include: !x.include } : x)))
                      }
                    />
                  </td>
                  <td>{fmtArea(c.area_m2)}</td>
                  <td>
                    <select
                      aria-label={`下絵${i + 1}の種類`}
                      value={c.recipe ?? ""}
                      onChange={(e) =>
                        setBulk(
                          bulk.map((x, j) =>
                            j === i
                              ? {
                                  ...x,
                                  recipe: e.target.value || null,
                                  include: e.target.value !== "" && x.include,
                                }
                              : x,
                          ),
                        )
                      }
                    >
                      <option value="">（候補なし）</option>
                      {recipes
                        .filter((r) => r.kind !== "city")
                        .map((r) => (
                          <option key={r.id} value={r.id}>
                            {r.name}
                          </option>
                        ))}
                    </select>
                  </td>
                  <td>{STRENGTH[c.hints[0]?.strength ?? 0] || "―"}</td>
                  <td className="kr-small">
                    {c.adopted_site !== null
                      ? "採用済み"
                      : c.children.length > 0
                        ? "内側に区画あり"
                        : (c.warning ?? "")}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          <div className="kr-row">
            <button
              type="button"
              disabled={busyAll || !bulk.some((c) => c.include && c.recipe)}
              onClick={() => {
                const list = bulk
                  .filter((c) => c.include && c.recipe)
                  .map((c) => ({ underlay: c.id, recipe: c.recipe!, capacity_factor: 1 }));
                void adopt(list, `${list.length} か所をまとめて採用しました`);
              }}
            >
              まとめて採用（{bulk.filter((c) => c.include && c.recipe).length}）
            </button>
            <button type="button" onClick={() => setBulk(null)}>
              閉じる
            </button>
          </div>
        </>
      ) : null}
    </section>
  );

  return {
    map,
    adoptPanel,
    bulkPanel,
    /** 下絵の道具が地図のクリックを使っている */
    capturing: mode !== null,
    clear: () => select(null),
    selected: selId,
  };
}
