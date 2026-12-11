// Rust（src-tauri/src/commands.rs）のコマンドの型付き呼び出し。命名は <domain>_<verb>（02章 §4.2）。
import { Channel, invoke } from "@tauri-apps/api/core";
import { call, type InvokeFn } from "@kasou/ui-core";

const inv: InvokeFn = (cmd, args) => invoke(cmd, args);

export interface AppInfo {
  name: string;
  version: string;
  log_dir: string;
  debug: boolean;
}

export interface ProjectMeta {
  uuid: string;
  name: string;
  product: string;
  created_at: number;
  saved_at: number | null;
  app_version: string;
  seed: number;
}

export interface ProjectInfo {
  path: string;
  meta: ProjectMeta;
  schema_versions: [string, number][];
  opened_report: {
    migrated: [string, number, number][];
    backup: string | null;
  } | null;
}

export type Progress =
  | { kind: "started"; job: number; name: string }
  | { kind: "step"; job: number; done: number; total: number }
  | { kind: "finished"; job: number; result: unknown; elapsed_ms: number }
  | { kind: "cancelled"; job: number }
  | {
      kind: "failed";
      job: number;
      error: { code: string; message_ja: string };
    };

export interface UrlCheck {
  allowed: boolean;
  reason: string | null;
}

export interface MapAttribution {
  text: string;
  url: string;
  processed_note: string;
}

export interface AlignIpInput {
  lon: number;
  lat: number;
  radius_m: number | null;
  transition: boolean;
}

export interface AlignCurve {
  ip: number;
  deflection_deg: number;
  radius_m: number;
  auto: boolean;
  transition_m: number;
  tangent_len_m: number;
  curve_len_m: number;
}

export interface AlignView {
  valid: boolean;
  total_len_m: number;
  curves: AlignCurve[];
  issues: { error: boolean; message: string }[];
  line: [number, number][];
}

export interface VipInput {
  s_m: number;
  z_m: number;
  rv_m: number | null;
}

export interface RangeInput {
  from_m: number;
  to_m: number;
  kind?: string | null;
  v_kmh?: number | null;
}

export interface AttrsInput {
  gauges: string;
  electrification: string;
  dead_section: string | null;
  max_speed_kmh: number | null;
}

export const DEFAULT_ATTRS: AttrsInput = {
  gauges: "1067",
  electrification: "dc1500",
  dead_section: null,
  max_speed_kmh: null,
};

export interface Connect {
  segment: number;
  lon?: number;
  lat?: number;
  offset_m?: number;
}

export interface SwitchZone {
  from_m: number;
  to_m: number;
  number: number;
}

export interface ProfileInput {
  ips: AlignIpInput[];
  vips: VipInput[] | null;
  manual_structures: { kind: string; from_m: number; to_m: number }[];
  class: "main" | "submain" | "siding";
  relaxed: boolean;
  track_count: number;
  cost_mode: boolean;
  level_crossings?: number[];
  manual_speeds?: RangeInput[];
  switch_zones?: SwitchZone[];
  exclude_segment?: number | null;
}

export interface ProfileView {
  total_len_m: number;
  ground_available: boolean;
  ground: [number, number | null][];
  vips: VipInput[];
  rail: [number, number][];
  grades: { from_m: number; to_m: number; permil: number }[];
  structures: {
    kind: string;
    label: string;
    from_m: number;
    to_m: number;
    manual: boolean;
  }[];
  speed: { from_m: number; to_m: number; v_kmh: number; reason: string }[];
  violations: {
    error: boolean;
    from_m: number;
    to_m: number;
    message: string;
  }[];
  can_commit: boolean;
  notes: string[];
  crossings: {
    s_m: number;
    s_other: number;
    segment: number;
    track: number;
    z_self: number;
    z_other: number;
    dz: number;
    required: number;
    ok: boolean;
    above: boolean;
    level: boolean;
    fix_z: number | null;
  }[];
  cost: {
    items: {
      key: string;
      label: string;
      quantity: number;
      unit: string;
      amount: number;
    }[];
    total: number;
  } | null;
}

export interface CommitResult {
  label: string;
  segments: number[];
  line_id: number;
}

export interface NetView {
  segments: {
    id: number;
    track_class: string;
    parallel: boolean;
    length_m: number;
    line: [number, number][];
    lines: number[];
    color: string | null;
  }[];
  lines: {
    id: number;
    name: string;
    color: string | null;
    length_m: number;
    start_km_m: number;
    km_from: string;
    km_to: string;
    segments: number;
    breaks: { distance_m: number; km_m: number }[];
  }[];
  nodes: {
    id: number;
    kind: "switch" | "crossing";
    lon: number;
    lat: number;
    number: number | null;
  }[];
  issues: string[];
}

export interface SegDetail {
  id: number;
  parent: number | null;
  children: number[];
  offset_m: number;
  length_m: number;
  ips: AlignIpInput[];
  vips: VipInput[];
  class: "main" | "submain" | "siding" | "depot";
  attrs: AttrsInput;
  structures: RangeInput[];
  speeds: RangeInput[];
  start_locked: boolean;
  end_locked: boolean;
  lines: number[];
  switches: [number, number][];
  switch_zones: SwitchZone[];
}

export interface UpdateInput {
  segment: number;
  ips: AlignIpInput[];
  vips: VipInput[];
  class: string;
  attrs: AttrsInput;
  attrs_to_group: boolean;
  structures: RangeInput[];
  speeds: RangeInput[];
  relaxed: boolean;
}

export interface CrossoverInput {
  from: number;
  to: number;
  at_m: number;
  reverse: boolean;
  number: number;
}

export interface LineInput {
  id: number;
  name: string;
  color: string | null;
  start_km_m: number;
  breaks: { distance_m: number; km_m: number }[];
}

export interface TrackSettings {
  clearance: {
    structure_m: number;
    gauge_electrified_m: number;
    gauge_non_electrified_m: number;
  };
  unit_costs: Record<string, number>;
}

export interface NetCost {
  total: number;
  segments: [number, number][];
  switches: number;
  switch_cost: number;
  notes: string[];
}

export interface Candidate {
  key: string;
  name: string;
  ips: AlignIpInput[];
  line: [number, number][];
  stats: {
    length_m: number;
    max_grade_permil: number;
    mean_grade_permil: number;
    min_radius_m: number | null;
    tunnel_m: number;
    bridge_viaduct_m: number;
    earthwork_m3: number;
    cost: number | null;
    run_time_s: number;
  };
  valid: boolean;
  errors: number;
}

export interface CandidatesView {
  cell_m: number;
  candidates: Candidate[];
  notes: string[];
}

export const api = {
  appInfo: () => call<AppInfo>(inv, "app_info"),
  projectNew: (name: string) => call<ProjectInfo | null>(inv, "project_new", { name }),
  projectOpen: () => call<ProjectInfo | null>(inv, "project_open"),
  projectClose: () => call<void>(inv, "project_close"),
  projectCurrent: () => call<ProjectInfo | null>(inv, "project_current"),
  projectSave: () => call<ProjectInfo>(inv, "project_save"),
  editUndo: () => call<string>(inv, "edit_undo"),
  editRedo: () => call<string>(inv, "edit_redo"),
  diagHeavyCalc: (durationMs: number, onProgress: (p: Progress) => void) => {
    const ch = new Channel<Progress>();
    ch.onmessage = onProgress;
    return call<number>(inv, "diag_heavy_calc", { durationMs, onProgress: ch });
  },
  diagCancel: (job: number) => call<boolean>(inv, "diag_cancel", { job }),
  diagCheckUrl: (url: string) => call<UrlCheck>(inv, "diag_check_url", { url }),
  diagPanic: () => call<void>(inv, "diag_panic"),
  logFrontend: (level: "info" | "warn" | "error", message: string) =>
    call<void>(inv, "log_frontend", { level, message }),
  openLogDir: () => call<void>(inv, "open_log_dir"),
  mapAttribution: () => call<MapAttribution>(inv, "map_attribution"),
  openAttributionLink: () => call<void>(inv, "open_attribution_link"),
  alignCompute: (ips: AlignIpInput[]) => call<AlignView>(inv, "align_compute", { ips }),
  profileCompute: (input: ProfileInput) => call<ProfileView>(inv, "profile_compute", { input }),
  networkCommit: (input: {
    profile: ProfileInput;
    track_count: number;
    connect_start?: Connect | null;
    connect_end?: Connect | null;
    attrs?: AttrsInput;
  }) => call<CommitResult>(inv, "network_commit", { input }),
  networkDetail: (id: number) => call<SegDetail>(inv, "network_detail", { id }),
  networkUpdate: (input: UpdateInput) => call<void>(inv, "network_update", { input }),
  networkDelete: (id: number) => call<void>(inv, "network_delete", { id }),
  networkDetach: (id: number) => call<void>(inv, "network_detach", { id }),
  networkCrossover: (input: CrossoverInput) => call<number>(inv, "network_crossover", { input }),
  networkSwitchNumber: (node: number, number: number) =>
    call<void>(inv, "network_switch_number", { node, number }),
  networkLineUpdate: (input: LineInput) => call<void>(inv, "network_line_update", { input }),
  networkCost: () => call<NetCost>(inv, "network_cost"),
  trackSettingsGet: () => call<TrackSettings>(inv, "track_settings_get"),
  trackSettingsSet: (settings: TrackSettings) =>
    call<void>(inv, "track_settings_set", { settings }),
  routeCancel: () => call<void>(inv, "route_cancel"),
  routeProgress: () => call<number>(inv, "route_progress"),
  networkView: () => call<NetView>(inv, "network_view"),
  routeCandidates: (input: { ips: AlignIpInput[]; cost_mode: boolean; class: string }) =>
    call<CandidatesView>(inv, "route_candidates", { input }),
  costModeGet: () => call<boolean>(inv, "cost_mode_get"),
  costModeSet: (on: boolean) => call<void>(inv, "cost_mode_set", { on }),
};
