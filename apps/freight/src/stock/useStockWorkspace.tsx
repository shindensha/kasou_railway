// 車両モード（M3）：中央に編成・個体・形式、右に走行計算、下ドックに運転曲線。
// 変更はどれも1つの「元に戻す」操作になる（サービス側で行の差分として記録）。
// 「貨車」タブで貨車形式の区分と貨車個体の状態を扱う（FT-301）。
// trace: T-301, T-304, T-307, FT-002, FT-005, FT-301
import { useCallback, useEffect, useState } from "react";
import { formatApiError, toast, type ApiError } from "@kasou/ui-core";
import {
  api,
  type NetView,
  type RunInput,
  type RunView,
  type StockView,
  type WagonsView,
  type ContainersView,
} from "../ipc";
import { loadRunOptions } from "../station/runOptions";
import { ConsistEditor } from "./ConsistEditor";
import { MAX_COMPARE, RunChart } from "./RunChart";
import { RunPanel, type PlatformOption, type StationTrackOption } from "./RunPanel";
import { TypeEditor } from "./TypeEditor";
import { UnitsPanel } from "./UnitsPanel";
import { WagonsPanel } from "./WagonsPanel";
import { ContainersPanel } from "./ContainersPanel";

type Tab = "consist" | "unit" | "wagon" | "container" | "type";
const TABS: [Tab, string][] = [
  ["consist", "編成"],
  ["unit", "個体"],
  ["wagon", "貨車"],
  ["container", "コンテナ"],
  ["type", "形式"],
];

const EMPTY: StockView = { types: [], units: [], consists: [] };
const EMPTY_WAGONS: WagonsView = { categories: [], types: [], wagons: [], products: [] };
const EMPTY_CONTAINERS: ContainersView = {
  types: [],
  containers: [],
  decks: [],
  sizes: [],
  kinds: [],
  products: [],
};

export function useStockWorkspace(active: boolean, hasProject: boolean) {
  const [view, setView] = useState<StockView>(EMPTY);
  const [wagons, setWagons] = useState<WagonsView>(EMPTY_WAGONS);
  const [containers, setContainers] = useState<ContainersView>(EMPTY_CONTAINERS);
  const [lines, setLines] = useState<NetView["lines"]>([]);
  const [stTracks, setStTracks] = useState<StationTrackOption[]>([]);
  const [stPlatforms, setStPlatforms] = useState<PlatformOption[]>([]);
  const [rev, setRev] = useState(0);
  const [busy, setBusy] = useState(false);
  const [tab, setTab] = useState<Tab>("consist");
  const [selected, setSelected] = useState<number | null>(null);
  const [run, setRun] = useState<RunView | null>(null);
  // 運転曲線の比較に残した案（T-305、最大3）
  const [compare, setCompare] = useState<RunView[]>([]);
  const [runErr, setRunErr] = useState<string | null>(null);

  useEffect(() => {
    if (!hasProject) {
      setView(EMPTY);
      setWagons(EMPTY_WAGONS);
      setContainers(EMPTY_CONTAINERS);
      setLines([]);
      setStTracks([]);
      setStPlatforms([]);
      setRun(null);
      setRunErr(null);
      setCompare([]);
      return;
    }
    if (!active) return;
    let alive = true;
    Promise.all([
      api.stockView(),
      api.networkView(),
      loadRunOptions(),
      api.wagonView(),
      api.containerView(),
    ]).then(
      ([v, n, o, w, cv]) => {
        if (!alive) return;
        setView(v);
        setWagons(w);
        setContainers(cv);
        setLines(n.lines);
        setStTracks(o.tracks);
        setStPlatforms(o.platforms);
      },
      (e: ApiError) => toast.error(formatApiError(e)),
    );
    return () => {
      alive = false;
    };
  }, [active, hasProject, rev]);

  const refresh = useCallback(() => setRev((n) => n + 1), []);

  /** 操作を実行して一覧を読み直す。失敗はトーストで知らせ、呼び出し元にも伝える */
  const op = useCallback(
    async <T,>(f: () => Promise<T>, done?: string): Promise<T> => {
      setBusy(true);
      try {
        const r = await f();
        if (done) toast.success(done);
        return r;
      } catch (e) {
        toast.error(formatApiError(e as ApiError));
        throw e;
      } finally {
        setBusy(false);
        refresh();
      }
    },
    [refresh],
  );
  const fire = <T,>(f: () => Promise<T>, done?: string) => void op(f, done).catch(() => undefined);

  const consist = view.consists.find((c) => c.id === selected) ?? view.consists[0] ?? null;
  const freeUnits = view.units.filter((u) => u.consist_id === null);

  const center = !hasProject ? (
    <div className="placeholder">
      <div>
        <strong>車両</strong>
        <p>プロジェクトを開くと、車両の形式・個体・編成を作れます。</p>
      </div>
    </div>
  ) : (
    <div className="kr-stock">
      <div className="kr-seg" role="tablist" aria-label="車両の表示">
        {TABS.map(([id, label]) => (
          <button
            key={id}
            type="button"
            role="tab"
            aria-selected={tab === id}
            className={tab === id ? "is-active" : ""}
            onClick={() => setTab(id)}
          >
            {label}
          </button>
        ))}
      </div>
      {tab === "consist" ? (
        view.consists.length === 0 ? (
          <p className="kr-muted">
            編成がありません。「個体」で個体を選んで編成を作るか、「形式」の「見本を追加」で見本の編成を作れます。
          </p>
        ) : (
          <>
            <div className="kr-row">
              <select
                aria-label="編成を選ぶ"
                value={consist?.id ?? ""}
                onChange={(e) => setSelected(Number(e.target.value))}
              >
                {view.consists.map((c) => (
                  <option key={c.id} value={c.id}>
                    {c.name}（{c.slots.length} 個体）
                  </option>
                ))}
              </select>
            </div>
            {consist ? (
              <ConsistEditor
                key={consist.id}
                consist={consist}
                freeUnits={freeUnits}
                others={view.consists.filter((c) => c.id !== consist.id)}
                types={view.types}
                busy={busy}
                onSave={(input) => fire(() => api.stockConsistSave(input), "編成を保存しました")}
                onSplit={(at) =>
                  fire(async () => {
                    const id = await api.stockConsistSplit(consist.id, at);
                    setSelected(id);
                  }, "切り離しました（後ろ側を新しい編成にしました）")
                }
                onCouple={(other, atFront) =>
                  fire(() => api.stockConsistCouple(consist.id, other, atFront), "連結しました")
                }
                onTurn={() => fire(() => api.stockConsistTurn(consist.id))}
                onDelete={() =>
                  fire(async () => {
                    await api.stockConsistDelete(consist.id);
                    setSelected(null);
                  }, "編成を解散しました（個体は残ります）")
                }
              />
            ) : null}
          </>
        )
      ) : tab === "wagon" ? (
        <WagonsPanel
          view={wagons}
          busy={busy}
          onSaveSpec={(typeId, spec) =>
            fire(
              () => api.wagonSpecSave({ type_id: typeId, spec }),
              spec ? "貨車の設定を保存しました" : "貨車の設定を外しました",
            )
          }
          onAct={(ids, action) => fire(() => api.wagonAct({ ids, action }))}
        />
      ) : tab === "container" ? (
        <ContainersPanel
          view={containers}
          busy={busy}
          onEdit={(e, ok) => fire(() => api.containerEdit(e), ok)}
        />
      ) : tab === "unit" ? (
        <UnitsPanel
          units={view.units}
          types={view.types}
          consists={view.consists}
          busy={busy}
          onAdd={(input) => fire(() => api.stockUnitsAdd(input), "個体を追加しました")}
          onRename={(id, code) => fire(() => api.stockUnitRename(id, code))}
          onDelete={(ids) => fire(() => api.stockUnitsDelete(ids), "個体を消しました")}
          onCreateConsist={(name, units) =>
            fire(async () => {
              const id = await api.stockConsistSave({
                id: null,
                name,
                slots: units.map((unit) => ({ unit, reversed: false, load_t: 0 })),
              });
              setSelected(id);
              setTab("consist");
            }, "編成を作りました")
          }
        />
      ) : (
        <TypeEditor
          types={view.types}
          busy={busy}
          onSave={(id, data) => op(() => api.stockTypeSave(id, data), "形式を保存しました")}
          onDelete={(id) => fire(() => api.stockTypeDelete(id), "形式を消しました")}
          onSamples={() => fire(() => api.stockAddSamples(), "見本を追加しました")}
        />
      )}
    </div>
  );

  const doRun = (input: RunInput) => {
    setBusy(true);
    setRunErr(null);
    api.runCompute(input).then(
      (r) => {
        setRun(r);
        setBusy(false);
      },
      (e: ApiError) => {
        setRun(null);
        setRunErr(formatApiError(e));
        setBusy(false);
      },
    );
  };

  const right = hasProject ? (
    <RunPanel
      consists={view.consists}
      lines={lines}
      tracks={stTracks}
      platforms={stPlatforms}
      busy={busy}
      result={run}
      error={runErr}
      onRun={doRun}
    />
  ) : (
    <p className="kr-muted">プロジェクトが開かれていません。</p>
  );

  const dock = (
    <RunChart
      run={run}
      compare={compare}
      onPin={() => {
        if (run) setCompare((c) => [...c, run].slice(-MAX_COMPARE));
      }}
      onUnpin={(i) => setCompare((c) => c.filter((_, k) => k !== i))}
    />
  );

  return { center, right, dock, refresh };
}
