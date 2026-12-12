// 走行計算で選べる駅の番線とホーム（車両モードの走行計算から使う、T-201・T-202）。
// trace: T-201, T-202
import { api } from "../ipc";
import type { PlatformOption, StationTrackOption } from "../stock/RunPanel";
import { trackName } from "./labels";

export async function loadRunOptions(): Promise<{
  tracks: StationTrackOption[];
  platforms: PlatformOption[];
}> {
  const list = await api.stationList();
  const details = await Promise.all(list.map((s) => api.stationDetail(s.id)));
  const tracks: StationTrackOption[] = [];
  const platforms: PlatformOption[] = [];
  for (const d of details) {
    for (const t of d.tracks) {
      tracks.push({ id: t.id, label: `${d.station.name} ${trackName(t)}` });
    }
    for (const p of d.platforms) {
      const t = d.tracks.find((x) => x.id === p.segment);
      platforms.push({
        id: p.id,
        segment: p.segment,
        label: `${d.station.name} ${t ? trackName(t) : `線路 ${p.segment}`}（有効長 ${Math.round(p.effective_len_m)} m）`,
      });
    }
  }
  return { tracks, platforms };
}
