// 線路モードの状態（下書き・編集中の線路・道具）。モードを切り替えても消えないよう、画面の部品の外に置く（M2 の仕上げ）。
// trace: T-105, T-111
import { useSyncExternalStore } from "react";
import {
  DEFAULT_ATTRS,
  type AttrsInput,
  type Connect,
  type RangeInput,
  type SegDetail,
  type VipInput,
} from "../ipc";
import { draftReducer, type DraftAction, type DraftIp } from "./draft";

export type LineClass = "main" | "submain" | "siding";
export type Tool = "draw" | "select";

export interface TrackState {
  tool: Tool;
  ips: DraftIp[];
  /** 編集した VIP（null なら地表から自動） */
  vips: VipInput[] | null;
  lineClass: LineClass;
  relaxed: boolean;
  trackCount: 1 | 2 | 4;
  attrs: AttrsInput;
  structures: RangeInput[];
  speeds: RangeInput[];
  /** 平面交差にする相手の線路 */
  levelCrossings: number[];
  /** 始点・終点を既存の線路に分岐でつなぐ */
  connectStart: Connect | null;
  connectEnd: Connect | null;
  /** 確定した線路を編集しているとき、その詳細 */
  editing: SegDetail | null;
  /** 選んでいる確定した線路 */
  selected: number | null;
}

export const initialTrackState: TrackState = {
  tool: "draw",
  ips: [],
  vips: null,
  lineClass: "main",
  relaxed: false,
  trackCount: 1,
  attrs: DEFAULT_ATTRS,
  structures: [],
  speeds: [],
  levelCrossings: [],
  connectStart: null,
  connectEnd: null,
  editing: null,
  selected: null,
};

/** IP の操作に合わせて、端の接続を外す（動かした端・増えて端でなくなった点はつながらない）。 */
export function applyDraft(s: TrackState, a: DraftAction): TrackState {
  const ips = draftReducer(s.ips, a);
  let { connectStart, connectEnd, vips } = s;
  const n = s.ips.length;
  switch (a.type) {
    case "add":
      connectEnd = null;
      break;
    case "remove":
      if (a.index === 0) connectStart = null;
      if (a.index === n - 1) connectEnd = null;
      break;
    case "move":
      if (a.index === 0) connectStart = null;
      if (a.index === n - 1) connectEnd = null;
      break;
    case "clear":
    case "replace":
      connectStart = null;
      connectEnd = null;
      break;
    default:
      break;
  }
  // 平面の形が変わったら、下書きでは VIP を地表から作り直す（編集中は残し、長さに合わせて伸び縮みさせる）
  const shapeChanged = a.type !== "setTransition" || s.ips[a.index]?.transition !== a.on;
  if (shapeChanged && !s.editing) vips = null;
  return { ...s, ips, connectStart, connectEnd, vips };
}

/** 編集中の VIP を新しい延長に合わせて伸び縮みさせる（始点 0・終点＝延長）。 */
export function rescaleVips(vips: VipInput[], newLen: number): VipInput[] {
  const old = vips[vips.length - 1]?.s_m ?? 0;
  if (!(old > 0) || !(newLen > 0) || Math.abs(old - newLen) < 0.01) return vips;
  const k = newLen / old;
  return vips.map((v, i) => ({
    ...v,
    s_m: i === vips.length - 1 ? newLen : Math.round(v.s_m * k * 100) / 100,
  }));
}

/** 確定した線路の詳細から、編集の状態を作る。 */
export function startEditing(s: TrackState, d: SegDetail): TrackState {
  return {
    ...s,
    tool: "draw",
    ips: d.ips.map((p) => ({
      lon: p.lon,
      lat: p.lat,
      radius_m: p.radius_m,
      transition: p.transition,
    })),
    vips: d.vips.length >= 2 ? d.vips : null,
    lineClass: d.class === "depot" ? "siding" : d.class,
    attrs: d.attrs,
    structures: d.structures,
    speeds: d.speeds,
    levelCrossings: [],
    connectStart: null,
    connectEnd: null,
    trackCount: 1,
    editing: d,
    selected: d.id,
  };
}

/** 編集・下書きをやめて空にする（道具・線種などの設定は残す）。 */
export function clearDraft(s: TrackState): TrackState {
  return {
    ...s,
    ips: [],
    vips: null,
    structures: [],
    speeds: [],
    levelCrossings: [],
    connectStart: null,
    connectEnd: null,
    editing: null,
  };
}

type Listener = () => void;

/** 小さな状態の入れ物（React の外に置き、useSyncExternalStore で読む）。 */
export function createStore<T>(init: T) {
  let state = init;
  const listeners = new Set<Listener>();
  return {
    get: () => state,
    set(f: (s: T) => T) {
      const next = f(state);
      if (next !== state) {
        state = next;
        listeners.forEach((l) => l());
      }
    },
    subscribe(l: Listener) {
      listeners.add(l);
      return () => {
        listeners.delete(l);
      };
    },
  };
}

export const trackStore = createStore<TrackState>(initialTrackState);

export function useTrackState(): TrackState {
  return useSyncExternalStore(trackStore.subscribe, trackStore.get, trackStore.get);
}
