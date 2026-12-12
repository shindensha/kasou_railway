// trace: T-105, T-111, T-112
import { describe, expect, it } from "vitest";
import { DEFAULT_ATTRS, type SegDetail } from "../ipc";
import {
  applyDraft,
  clearDraft,
  createStore,
  initialTrackState,
  rescaleVips,
  startEditing,
  type TrackState,
} from "./store";

const ip = (lon: number) => ({
  lon,
  lat: 35,
  radius_m: null,
  transition: true,
});

describe("線路モードの状態（M2 の仕上げ）", () => {
  it("端の IP を動かす・消す・後ろに足すと、その端のつなぎ先を外す", () => {
    let s: TrackState = { ...initialTrackState, ips: [ip(1), ip(2), ip(3)] };
    s = {
      ...s,
      connectStart: { segment: 7, lon: 1, lat: 35 },
      connectEnd: { segment: 8, lon: 3, lat: 35 },
    };
    expect(
      applyDraft(s, { type: "move", index: 1, lon: 2.5, lat: 35 }).connectStart,
    ).not.toBeNull();
    expect(applyDraft(s, { type: "move", index: 0, lon: 1.1, lat: 35 }).connectStart).toBeNull();
    expect(applyDraft(s, { type: "remove", index: 2 }).connectEnd).toBeNull();
    const added = applyDraft(s, { type: "add", lon: 4, lat: 35 });
    expect(added.connectEnd).toBeNull();
    expect(added.connectStart).not.toBeNull();
    expect(applyDraft(s, { type: "clear" }).connectStart).toBeNull();
  });

  it("下書きでは形が変わると VIP を作り直し、編集中は残す", () => {
    const vips = [
      { s_m: 0, z_m: 1, rv_m: null },
      { s_m: 1000, z_m: 2, rv_m: null },
    ];
    const s: TrackState = { ...initialTrackState, ips: [ip(1), ip(2)], vips };
    expect(applyDraft(s, { type: "move", index: 1, lon: 2.1, lat: 35 }).vips).toBeNull();
    const d: SegDetail = {
      id: 5,
      parent: null,
      children: [],
      offset_m: 0,
      length_m: 1000,
      ips: [ip(1), ip(2)],
      vips,
      class: "main",
      attrs: DEFAULT_ATTRS,
      structures: [],
      speeds: [],
      start_locked: true,
      end_locked: false,
      lines: [],
      switches: [],
      switch_zones: [],
    };
    const e = startEditing(s, d);
    expect(e.editing?.id).toBe(5);
    expect(applyDraft(e, { type: "move", index: 1, lon: 2.1, lat: 35 }).vips).toEqual(vips);
    expect(rescaleVips(vips, 1500)).toEqual([
      { s_m: 0, z_m: 1, rv_m: null },
      { s_m: 1500, z_m: 2, rv_m: null },
    ]);
    const c = clearDraft(e);
    expect(c.editing).toBeNull();
    expect(c.ips).toEqual([]);
  });

  it("入れ物は変わったときだけ知らせる", () => {
    const st = createStore({ n: 1 });
    let calls = 0;
    const off = st.subscribe(() => calls++);
    st.set((x) => x);
    st.set((x) => ({ n: x.n + 1 }));
    off();
    st.set((x) => ({ n: x.n + 1 }));
    expect(calls).toBe(1);
    expect(st.get().n).toBe(3);
  });
});
