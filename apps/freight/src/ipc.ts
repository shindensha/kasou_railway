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
  /** 建築限界（null：標準、トンネルは狭小とみなす）"reduced" | "standard" | "large"（FT-009） */
  clearance?: string | null;
  /** 許容軸重 [t]（null：線種の既定。本線・副本線 18 t、側線 16 t） */
  max_axle_load_t?: number | null;
}

export const DEFAULT_ATTRS: AttrsInput = {
  gauges: "1067",
  electrification: "dc1500",
  dead_section: null,
  max_speed_kmh: null,
  clearance: null,
  max_axle_load_t: null,
};

/** 建築限界の種類（FT-009）：高さ・幅 [m] */
export const CLEARANCES: [string, string][] = [
  ["", "既定（標準。トンネルは狭小）"],
  ["reduced", "狭小（高さ 3.90 m・幅 3.00 m）"],
  ["standard", "標準（高さ 4.10 m・幅 3.00 m）"],
  ["large", "大形（高さ 4.50 m・幅 3.40 m）"],
];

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
  /** 制限速度の上書き（T-203） */
  speed_kmh?: number | null;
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

// ---- 産業：拠点（FT-206・FT-209・FT-211） ----

export type SiteKind = "raw" | "processor" | "warehouse" | "consumer" | "city";

export interface Flow {
  product: string;
  name: string;
  /** 1日の量 [t] */
  t_day: number;
  /** 標準の出荷ロットに直した1日の数 */
  lots_day: number;
  carriers: string[];
}

export interface SiteCapacity {
  capacity_t_day: number | null;
  storage_t: number | null;
  inputs: Flow[];
  outputs: Flow[];
  input_limit_t: number | null;
  output_limit_t: number | null;
}

export interface SiteView {
  id: number;
  recipe: string;
  name: string;
  lon: number;
  lat: number;
  area_m2: number;
  /** 多角形（点で置いた拠点は null） */
  polygon: [number, number][] | null;
  origin: string;
  underlay_key: string | null;
  capacity_factor: number;
  storage_floors: number;
  population: number | null;
  active: boolean;
  recipe_name: string;
  kind: SiteKind | null;
  kind_label: string;
  capacity: SiteCapacity | null;
  warnings: string[];
}

export interface RecipeChoice {
  id: string;
  name: string;
  kind: SiteKind;
  kind_label: string;
  industry: string;
  capacity_t_m2_day: number;
}

export interface SitesView {
  sites: SiteView[];
  recipes: RecipeChoice[];
  focus: number | null;
}

export interface SiteInput {
  recipe: string;
  name?: string;
  polygon?: [number, number][] | null;
  point?: [number, number] | null;
  area_m2?: number | null;
  capacity_factor?: number;
  storage_floors?: number;
  population?: number | null;
  active?: boolean;
}

export type SiteEdit =
  | { op: "create"; input: SiteInput }
  | { op: "update"; id: number; input: SiteInput }
  | { op: "delete"; id: number }
  | { op: "adopt"; items: AdoptInput[] };

export interface OutlookDay {
  day: number;
  date: { y: number; m: number; d: number };
  /** 0 ＝ 月曜 … 6 ＝ 日曜 */
  weekday: number;
  holiday: string | null;
  factor: number;
  produced_t: number;
  ready_t: number;
  status: string;
}

export interface SiteDetail extends SiteView {
  outlook: OutlookDay[];
  stores: string[];
}

// ---- 港（FT-212・FT-213） ----

export type PortKind = "strategic" | "hub" | "major" | "local";
export type TerminalKind = "container" | "bulk" | "liquid" | "general";

export interface TradeSpec {
  direction: "import" | "export";
  product: string;
  monthly_t: number;
  ship_lot_t: number;
  lead_time_days: number;
}

export interface PortTerminal {
  kind: TerminalKind;
  storage: number;
  handling_per_day: number;
  gate_per_day: number;
  free_time_days: number;
  trades: TradeSpec[];
  liner_weekday?: number;
  cutoff_minute?: number;
  box_t?: number;
}

export interface PortView {
  id: number;
  code: string;
  name: string;
  kind: PortKind;
  lon: number;
  lat: number;
  /** 港域（GeoJSON の Polygon / MultiPolygon） */
  area: { type: string; coordinates: unknown } | null;
  mooring_m: number;
  enabled: boolean;
  capacity_factor: number;
  terminals: PortTerminal[] | null;
  kind_label: string;
  scale: number;
  terminal_kinds: TerminalKind[];
  custom_terminals: boolean;
}

export interface PortsView {
  ports: PortView[];
  importable: number;
  attribution: string | null;
  focus: number | null;
}

export interface PortUpdate {
  id: number;
  enabled: boolean;
  capacity_factor: number;
  terminals?: PortTerminal[] | null;
}

export type PortEdit = { op: "import" } | { op: "update"; update: PortUpdate };

export interface TradeOutlook extends TradeSpec {
  name: string;
  ships: number;
  stockout_days: number;
  min_stock_t: number;
  avg_stock_t: number;
  first_eta: { y: number; m: number; d: number } | null;
}

export interface TerminalDetail extends PortTerminal {
  label: string;
  unit: string;
  trades: TradeOutlook[];
  next_call: { y: number; m: number; d: number } | null;
  next_departure: { y: number; m: number; d: number } | null;
  cutoff: string | null;
  import_boxes_per_call: number | null;
}

export interface PortDetail extends PortView {
  terminal_details: TerminalDetail[];
  available_terminals: PortTerminal[];
  product_names?: Record<string, string>;
  outlook_days: number;
}

// ---- 下絵（FT-207・FT-208・FT-210） ----

export interface UnderlayHint {
  recipe: string;
  /** 種類の名前（社名ではない） */
  name: string;
  kind: SiteKind | null;
  /** 3 タグ・2 強いキーワード・1 弱いキーワード */
  strength: number;
}

export interface UnderlayItem {
  id: number;
  category: string;
  category_label: string;
  area_m2: number;
  parent: number | null;
  children: number[];
  min_zoom: number;
  hints: UnderlayHint[];
  polygon: [number, number][];
  complex: boolean;
  adopted_site: number | null;
}

export interface UnderlayView {
  items: UnderlayItem[];
  truncated: boolean;
  missing: boolean;
}

export interface SplitPart {
  polygon: [number, number][];
  area_m2: number;
}

export interface BulkCandidate extends UnderlayItem {
  include: boolean;
  recipe: string | null;
  warning: string | null;
}

export interface AdoptInput {
  underlay: number;
  recipe: string;
  name?: string;
  polygon?: [number, number][] | null;
  capacity_factor?: number;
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
  // 車両（M3）
  stockView: () => call<StockView>(inv, "stock_view"),
  stockTypeSave: (id: number | null, data: TypeDto) =>
    call<number>(inv, "stock_type_save", { id, data }),
  stockTypeDelete: (id: number) => call<void>(inv, "stock_type_delete", { id }),
  stockAddSamples: () => call<void>(inv, "stock_add_samples"),
  stockUnitsAdd: (input: AddUnitsInput) => call<number[]>(inv, "stock_units_add", { input }),
  stockUnitRename: (id: number, code: string) => call<void>(inv, "stock_unit_rename", { id, code }),
  stockUnitsDelete: (ids: number[]) => call<void>(inv, "stock_units_delete", { ids }),
  stockConsistSave: (input: ConsistInput) => call<number>(inv, "stock_consist_save", { input }),
  stockConsistDelete: (id: number) => call<void>(inv, "stock_consist_delete", { id }),
  stockConsistSplit: (id: number, at: number) =>
    call<number>(inv, "stock_consist_split", { id, at }),
  stockConsistCouple: (id: number, other: number, atFront: boolean) =>
    call<void>(inv, "stock_consist_couple", { id, other, atFront }),
  stockConsistTurn: (id: number) => call<void>(inv, "stock_consist_turn", { id }),
  // ダイヤ（M5、T-401・T-402・T-405・T-502）
  diagramView: (lineId: number | null) => call<DiagramView>(inv, "diagram_view", { lineId }),
  trainSave: (input: { view_line: number | null; train: TrainInput }) =>
    call<DiagramView>(inv, "train_save", { input }),
  trainCellEdit: (input: { view_line: number | null; edit: CellEdit }) =>
    call<DiagramView>(inv, "train_cell_edit", { input }),
  trainDragStop: (input: {
    view_line: number | null;
    train: number;
    station: number;
    dep_ms: number;
  }) => call<DiagramView>(inv, "train_drag_stop", { input }),
  trainsDelete: (input: { view_line: number | null; ids: number[] }) =>
    call<DiagramView>(inv, "trains_delete", { input }),
  trainsShift: (input: { view_line: number | null; ids: number[]; delta_ms: number }) =>
    call<DiagramView>(inv, "trains_shift", { input }),
  trainsAdjust: (input: { line_id: number; relax: AdjustRelax[] } & AdjustSettings) =>
    call<AdjustView>(inv, "trains_adjust", { input }),
  proposalAccept: (input: { id: number; trains: number[] | null }) =>
    call<DiagramView>(inv, "proposal_accept", { input }),
  proposalReject: (id: number | null) => call<Proposal[]>(inv, "proposal_reject", { id }),
  adjustProgress: () => call<AdjustProgress>(inv, "adjust_progress"),
  adjustStop: (keep: boolean) => call<boolean>(inv, "adjust_stop", { keep }),
  // コンテナ（M5、FT-302）
  containerView: () => call<ContainersView>(inv, "container_view"),
  containerEdit: (input: ContainerEdit) => call<ContainersView>(inv, "container_edit", { input }),
  // 貨車（M5、FT-301）
  wagonView: () => call<WagonsView>(inv, "wagon_view"),
  wagonSpecSave: (input: { type_id: number; spec: WagonSpec | null }) =>
    call<WagonsView>(inv, "wagon_spec_save", { input }),
  wagonAct: (input: { ids: number[]; action: WagonAction }) =>
    call<WagonsView>(inv, "wagon_act", { input }),
  runCompute: (input: RunInput) => call<RunView>(inv, "run_compute", { input }),
  siteList: () => call<SitesView>(inv, "site_list"),
  siteEdit: (edit: SiteEdit) => call<SitesView>(inv, "site_edit", { edit }),
  siteDetail: (id: number, days: number) => call<SiteDetail>(inv, "site_detail", { id, days }),
  underlayQuery: (query: {
    west: number;
    south: number;
    east: number;
    north: number;
    zoom: number;
  }) => call<UnderlayView>(inv, "underlay_query", { query }),
  underlayGet: (ids: number[]) => call<UnderlayItem[]>(inv, "underlay_get", { ids }),
  underlaySplit: (id: number, polygon: [number, number][], knife: [number, number][]) =>
    call<[SplitPart, SplitPart]>(inv, "underlay_split", { id, polygon, knife }),
  underlayBulk: (area: [number, number][]) => call<BulkCandidate[]>(inv, "underlay_bulk", { area }),
  portList: () => call<PortsView>(inv, "port_list"),
  portEdit: (edit: PortEdit) => call<PortsView>(inv, "port_edit", { edit }),
  portDetail: (id: number, days: number) => call<PortDetail>(inv, "port_detail", { id, days }),
  runaroundCompute: (input: RunaroundInput) =>
    call<RunaroundView>(inv, "runaround_compute", { input }),
  // 駅と配線（M3：T-201〜T-204・FT-003）
  stationList: () => call<StationView[]>(inv, "station_list"),
  stationDetail: (id: number) => call<StationDetail>(inv, "station_detail", { id }),
  stationPlatforms: () => call<PlatformView[]>(inv, "station_platforms"),
  stationSave: (input: StationInput) => call<number>(inv, "station_save", { input }),
  stationDelete: (id: number) => call<void>(inv, "station_delete", { id }),
  stationRoleSet: (input: RoleInput) => call<void>(inv, "station_role_set", { input }),
  stationPlatformSave: (input: PlatformInput) =>
    call<number>(inv, "station_platform_save", { input }),
  stationPlatformDelete: (id: number) => call<void>(inv, "station_platform_delete", { id }),
  stationSwitchSpeed: (node: number, speed: number | null) =>
    call<void>(inv, "station_switch_speed", { node, speed }),
  stationAddTrack: (input: AddTrackInput) => call<number>(inv, "station_add_track", { input }),
  // 貨物駅の構内（FT-401）
  facilityView: (station: number) => call<FacilityView>(inv, "facility_view", { station }),
  facilityMap: () => call<FacilityLine[]>(inv, "facility_map"),
  facilityZoneAdd: (input: ZoneInput) => call<number[]>(inv, "facility_zone_add", { input }),
  facilitySpotSave: (input: SpotInput) => call<number>(inv, "facility_spot_save", { input }),
  facilitySpotDelete: (id: number) => call<null>(inv, "facility_spot_delete", { id }),
  facilityDockSave: (input: DockInput) => call<number>(inv, "facility_dock_save", { input }),
  facilityDockDelete: (id: number) => call<null>(inv, "facility_dock_delete", { id }),
  // 配線テンプレート・配線能力・留置線（M3：T-205・T-206・T-213）
  stationTemplates: () => call<TemplateView[]>(inv, "station_templates"),
  stationApplyTemplate: (station: number, template: string) =>
    call<number[]>(inv, "station_apply_template", { input: { station, template } }),
  stationCapability: (id: number, len: number) =>
    call<CapabilityView>(inv, "station_capability", { id, len }),
  stationStablingCheck: (input: StablingInput) =>
    call<StablingResult[]>(inv, "station_stabling_check", { input }),
  // 軌道回路・信号機（M3：T-207・T-208）
  signallingView: () => call<SignallingView>(inv, "signalling_view"),
  signallingGenerate: (aspects: AspectSet) =>
    call<GenerateResult>(inv, "signalling_generate", { input: { aspects } }),
  signallingClear: () => call<number>(inv, "signalling_clear"),
  signalAdd: (input: AddSignalInput) => call<number>(inv, "signal_add", { input }),
  signalUpdate: (input: UpdateSignalInput) => call<void>(inv, "signal_update", { input }),
  signalRemove: (id: number) => call<void>(inv, "signal_remove", { id }),
  jointAdd: (segment: number, atM: number) => call<number>(inv, "joint_add", { segment, atM }),
  jointRemove: (id: number) => call<void>(inv, "joint_remove", { id }),
  // 進路・連動（M3：T-209・T-210）
  routesView: () => call<RoutesView>(inv, "routes_view"),
  routesTry: (routes: number[]) => call<TryResult[]>(inv, "routes_try", { input: { routes } }),
  interlockSelfCheck: (steps: number) => call<SelfCheck>(inv, "interlock_self_check", { steps }),
  // 閉塞方式（M3：T-211）
  blocksView: () => call<SectionView[]>(inv, "blocks_view"),
  blockSet: (input: SetBlockInput) => call<void>(inv, "block_set", { input }),
};

// ---- 車両（M3：T-301・T-307・FT-002）と走行計算（T-304・FT-005） ----

/** 車両の区分 */
export type Category = "emu" | "dmu" | "loco" | "coach" | "wagon" | "high_speed";

/** 車両形式（曲線は [速度 km/h, 値]） */
export interface TypeDto {
  name: string;
  category: Category;
  max_speed_kmh: number;
  cars: number;
  car_length_m: number;
  empty_mass_t: number;
  capacity: number;
  mass_per_pax_kg: number;
  max_payload_t: number;
  gamma: number;
  res_a: number;
  res_b: number;
  res_c: number;
  tunnel_factor: number;
  /** none・accel（km/h/s）・force（kN） */
  traction: "none" | "accel" | "force";
  traction_curve: [number, number][];
  brake_curve: [number, number][];
  emergency_decel_kmhps: number;
  gauges: number[];
  power: string[];
  diesel: boolean;
  dead_sections: string[];
  /** 牽引定数 [勾配 ‰, 重量 t] */
  tonnage: [number, number][];
  coupler: string;
  /** 外形の高さ・幅 [m]（建築限界の照査、FT-009） */
  height_m: number;
  width_m: number;
  /** 1両の軸数（軸重＝重量÷全部の軸） */
  axles: number;
}

export interface TypeView {
  id: number;
  data: TypeDto;
  length_m: number;
  rated_mass_t: number;
  payload_limit_t: number;
  units: number;
}

export interface UnitView {
  id: number;
  code: string;
  type_id: number;
  type_name: string;
  category: Category;
  consist_id: number | null;
  odometer_km: number;
}

export interface Slot {
  unit: number;
  reversed: boolean;
  load_t: number;
}

export interface SlotView extends Slot {
  code: string;
  type_id: number;
  type_name: string;
  category: Category;
  length_m: number;
  payload_limit_t: number;
  /** 貨車の区分の記号（タキ・コキ など） */
  symbol?: string | null;
  /** 積んでいる危険物の区分（国連の分類番号、FT-305） */
  hazmat?: string | null;
  /** 連結の規則に反している（保存済みの並びでの検査） */
  violation?: boolean;
}

export interface TrainSummary {
  length_m: number;
  cars: number;
  mass_t: number;
  hauled_t: number;
  max_speed_kmh: number;
  start_force_kn: number;
  start_accel_kmhps: number;
  brake_decel_kmhps: number;
  gauges: number[];
}

export interface ConsistView {
  id: number;
  name: string;
  slots: SlotView[];
  summary: TrainSummary | null;
  issues: string[];
  /** 連結順序の規則の違反（FT-303・FT-305） */
  rules?: RuleIssue[];
  /** 換算両数 */
  conversion?: number;
  /** 外形の高さ（積んだコンテナを含む）と、通れる線路の建築限界（FT-307） */
  height_m?: number | null;
  clearance?: string | null;
}

export interface RuleIssue {
  severity: "error" | "warning";
  rule: string;
  positions: number[];
  message: string;
}

export interface StockView {
  types: TypeView[];
  units: UnitView[];
  consists: ConsistView[];
}

// ---- ダイヤ（T-401・T-402・T-405・T-502） ----

export interface ServiceKind {
  id: number;
  name: string;
  color: string;
  line_style: "solid" | "dashed" | "dashdot";
  priority: number;
  default_stop_rule: "all" | "ends";
  is_freight: boolean;
}

export type StopKindCode = "origin" | "stop" | "pass" | "opstop" | "terminus";

export interface StopView {
  station: number;
  station_name: string;
  kind: StopKindCode;
  arr: number | null;
  dep: number | null;
  track: number | null;
  min_dwell_s: number | null;
  /** 時刻を固定している（T-404） */
  pinned?: boolean;
  track_pinned?: boolean;
  km: number | null;
}

export interface TrainView {
  id: number;
  number: string;
  kind_id: number;
  kind_name: string;
  color: string;
  line_style: string;
  name: string | null;
  consist_id: number | null;
  line_id: number;
  reverse: boolean;
  margin_rate: number;
  /** 自動調整で変えない（T-505） */
  no_auto?: boolean;
  down: boolean;
  stops: StopView[];
  on_line: boolean;
}

export interface LineStation {
  id: number;
  name: string;
  from_m: number;
  to_m: number;
  km: number;
  tracks: [number, string][];
}

export interface DiagramMark {
  kind: "cross" | "overtake";
  station: number;
  km: number;
  t: number;
  trains: [number, number];
}

export type ConflictKind = "following" | "opposing" | "route" | "platform";

export interface ConflictView {
  kind: ConflictKind;
  label: string;
  trains: [number, number];
  numbers: [string, string];
  start: number;
  end: number;
  overlap_ms: number;
  place: string;
  km_from: number | null;
  km_to: number | null;
}

export interface DiagramView {
  /** 図表を作った順の番号（古い結果を捨てる、T-407） */
  seq?: number;
  lines: { id: number; name: string }[];
  line_id: number | null;
  stations: LineStation[];
  kinds: ServiceKind[];
  consists: [number, string][];
  trains: TrainView[];
  marks: DiagramMark[];
  conflicts: ConflictView[];
  warnings: string[];
}

export type AdjustPolicy = "express_first" | "first_come" | "min_delay";

/** 自動調整の設定（T-505） */
export interface AdjustSettings {
  policy: AdjustPolicy;
  /** 自動（局所修復で解けなければ全体最適化）・局所修復だけ・全体最適化 */
  method: "auto" | "local" | "global";
  max_wait_s: number;
  allow_new_stops: boolean;
  allow_origin_delay: boolean;
  allow_track_change: boolean;
  time_limit_s: number;
}

/** 計算中の暫定解（T-506） */
export interface AdjustProgress {
  running: boolean;
  best: {
    j: number;
    delay_s: number;
    unplaced: number;
    rounds: number;
    elapsed_ms: number;
  } | null;
  time_limit_s: number;
  /** 解けなかったので、原因を調べている（T-507） */
  diagnosing?: boolean;
}

/** 工事の要らない対策（T-508）。中身は Rust が作ったものをそのまま返す */
export type AdjustRelax =
  | { kind: "unpin"; train: number }
  | { kind: "unpin_track"; train: number; station: number }
  | { kind: "max_wait"; s: number }
  | { kind: "allow_new_stops" }
  | { kind: "allow_origin_delay" }
  | { kind: "allow_track_change" };

/** 解けない競合の、原因と対策の候補（T-507） */
export interface AdjustConflict {
  place: string;
  at_ms: number | null;
  trains: { id: number; number: string }[];
  causes: string[];
  /** 原因がこれ以上減らせないと確かめた */
  minimal: boolean;
  fixes: {
    text: string;
    effect: string;
    j: number;
    /** 線路の工事が要る */
    builds: boolean;
    /** この対策だけで路線全体が解けるか（分からなければ null） */
    solves_all: boolean | null;
    /** ボタンで当てられる対策。工事が要れば null */
    apply?: AdjustRelax[] | null;
  }[];
}

export interface AdjustDiagnosis {
  conflicts: AdjustConflict[];
  note: string | null;
  elapsed_ms: number;
}

export interface AdjustReport {
  solved: boolean;
  steps: string[];
  j: number | null;
  changed: number;
  reason: string | null;
  /** 全体最適化を使った */
  global?: boolean;
  /** 最適と示せた */
  optimal?: boolean;
  delay_s?: number;
  max_delay_s?: number;
  elapsed_ms?: number;
  /** 途中で止めた */
  stopped?: boolean;
  /** MILP を解いたソルバと回数（使わなければ null・0） */
  solver?: string | null;
  milps?: number;
  /** 解けなかったときの原因と対策 */
  diagnosis?: AdjustDiagnosis | null;
}

/** 変更案（T-508） */
export interface Proposal {
  id: number;
  line_id: number;
  title: string;
  recommended: boolean;
  /** 前提にした対策 */
  relaxed: string[];
  metrics: {
    j: number;
    delay_s: number;
    max_delay_s: number;
    extra_dwell_s: number;
    new_stops: number;
    track_changes: number;
    changed: number;
  };
  /** 列車ごとの終着の遅れ [ms] */
  late: Record<number, number>;
  report: AdjustReport;
  /** 採用した後の、変わる列車・印・残る競合 */
  trains: TrainView[];
  marks: DiagramView["marks"];
  conflicts: DiagramView["conflicts"];
}

/** 自動調整の結果。ダイヤはまだ変わっていない */
export interface AdjustView {
  report: AdjustReport;
  proposals: Proposal[];
  /** 今回の設定での案 */
  pick: number | null;
  /** 当てた対策 */
  relaxed: string[];
}

export interface StopEdit {
  station: number;
  kind?: "stop" | "pass" | "opstop";
  track?: number | null;
  min_dwell_s?: number | null;
  /** 時刻の固定（途中駅は発車、終着駅は到着）[ms]（T-404） */
  pinned_ms?: number | null;
}

/** 時刻表のセルの編集（T-404） */
export type CellEdit =
  | { field: "number"; train: number; value: string }
  | { field: "name"; train: number; value: string }
  | { field: "kind"; train: number; value: string }
  | { field: "stop"; train: number; station: number; value: string };

export interface TrainInput {
  id?: number | null;
  number: string;
  kind_id: number;
  name?: string | null;
  consist_id: number | null;
  line_id: number;
  reverse: boolean;
  from_station: number;
  to_station: number;
  dep_ms: number;
  margin_rate?: number | null;
  no_auto?: boolean;
  stops?: StopEdit[];
}

// ---- コンテナ（FT-302） ----

export type ContainerSize = "ft12" | "ft20" | "ft31" | "ft40";
export type ContainerKind = "dry" | "reefer" | "ventilated" | "tank" | "bulk" | "special";

export interface ContainerSpec {
  size: ContainerSize;
  kind: ContainerKind;
  tare_t: number;
  max_load_t: number;
  volume_m3: number;
  products: string[];
  owner: "railway" | "private";
  hazmat_ok: boolean;
  /** 背高（9ft6in。40ft の海上コンテナだけ） */
  high_cube: boolean;
  /** 海上コンテナ（FT-307） */
  marine?: boolean;
}

export type ContainerLocation =
  | { kind: "unplaced" }
  | { kind: "on_wagon"; wagon: number; slot: number; start_m: number }
  | { kind: "at_station"; station: number }
  | { kind: "at_site"; site: number };

export interface ContainerTypeView {
  id: number;
  name: string;
  spec: ContainerSpec;
  size_label: string;
  kind_label: string;
  length_m: number;
  height_m?: number;
  count: number;
  carries: [string, string][];
}

export interface ContainerView {
  id: number;
  number: string;
  type_id: number;
  type_name: string;
  size_label: string;
  kind_label: string;
  status: "empty" | "loaded";
  status_label: string;
  location: ContainerLocation;
  location_label: string;
  load: { product: string; tonnes: number } | null;
  product_name: string | null;
  gross_t: number;
}

export interface DeckView {
  wagon: number;
  code: string;
  deck_m: number;
  max_payload_t: number;
  used_m: number;
  gross_t: number;
  offset_m: number;
  items: [number, string, number, number][];
  consist_label: string | null;
  /** デッキの高さ・40ft 対応・低床（FT-307） */
  deck_height_m?: number;
  ft40_ok?: boolean;
  low_floor?: boolean;
  /** 積んだ状態の高さ（肩の余裕を含む）と、通れる線路の建築限界 */
  loaded_height_m?: number | null;
  clearance?: string | null;
}

export interface ContainersView {
  types: ContainerTypeView[];
  containers: ContainerView[];
  decks: DeckView[];
  sizes: [ContainerSize, string, number][];
  kinds: [ContainerKind, string][];
  products: [string, string][];
}

export type ContainerAction =
  | { kind: "load"; product: string; tonnes: number }
  | { kind: "unload" }
  | { kind: "stow"; wagon: number }
  | { kind: "unstow" }
  | { kind: "place"; location: ContainerLocation };

export type ContainerEdit =
  | { op: "save_type"; id: number | null; name: string; spec: ContainerSpec }
  | { op: "delete_type"; id: number }
  | { op: "add_samples" }
  | { op: "add"; type_id: number; prefix: string; start: number; count: number }
  | { op: "delete"; ids: number[] }
  | { op: "act"; ids: number[]; action: ContainerAction };

// ---- 貨車（FT-301） ----

export type WagonCategory = "tank" | "hopper" | "open" | "covered" | "flat" | "heavy" | "container";

export interface WagonSpec {
  category: WagonCategory;
  products: string[];
  volume_m3: number | null;
  deck_m: number | null;
  container_kinds: string[];
  /** デッキの高さ [m]。なければ標準の 1.0 m（FT-307） */
  deck_height_m?: number | null;
  /** 40ft コンテナを固定できる */
  ft40_ok?: boolean;
  hazmat_ok: boolean;
  kickable: boolean;
  conv_empty: number;
  conv_loaded: number;
}

export type WagonStatus =
  | { kind: "empty" }
  | { kind: "loading" }
  | { kind: "loaded" }
  | { kind: "unloading" }
  | { kind: "maintenance" }
  | { kind: "reserved"; lot: number };

export type WagonLocation =
  | { kind: "unplaced" }
  | { kind: "in_consist"; consist: number; position: number }
  | { kind: "on_track"; segment: number; offset_m: number }
  | { kind: "at_station"; station: number }
  | { kind: "at_site"; site: number };

export type WagonAction =
  | { kind: "start_loading"; product: string; tonnes: number }
  | { kind: "finish_loading" }
  | { kind: "start_unloading" }
  | { kind: "finish_unloading" }
  | { kind: "maintenance"; on: boolean }
  | { kind: "reserve"; lot: number }
  | { kind: "release" }
  | { kind: "place"; location: WagonLocation }
  | { kind: "set_home"; station: number | null };

export interface WagonTypeView {
  id: number;
  name: string;
  spec: WagonSpec | null;
  suggested: WagonSpec | null;
  symbol: string | null;
  units: number;
  length_m: number;
  empty_mass_t: number;
  max_payload_t: number;
  max_speed_kmh: number;
  carries: [string, string][];
}

export interface WagonView {
  id: number;
  code: string;
  type_id: number;
  type_name: string;
  symbol: string | null;
  status: WagonStatus;
  status_label: string;
  location: WagonLocation;
  location_label: string;
  load: { product: string; tonnes: number } | null;
  product_name: string | null;
  home: number | null;
  odometer_km: number;
  conversion: number | null;
}

export interface WagonsView {
  categories: { code: WagonCategory; symbol: string; label: string }[];
  types: WagonTypeView[];
  wagons: WagonView[];
  products: [string, string][];
}

export interface AddUnitsInput {
  type_id: number;
  prefix: string;
  start: number;
  count: number;
}

export interface ConsistInput {
  id: number | null;
  name: string;
  slots: Slot[];
}

export interface StopSpec {
  at_m: number;
  dwell_s: number;
}

/** 停車：ホーム（platform）か、経路の始点からの距離（at_m） */
export interface StopInput {
  at_m?: number | null;
  platform?: number | null;
  dwell_s: number;
}

export interface RunInput {
  consist_id: number;
  line_id: number;
  reverse: boolean;
  stops: StopInput[];
  /** 経由する線路（駅の番線など） */
  via?: number[];
  /** 推進運転（全区間 15 km/h 以下、FT-009） */
  propelling?: boolean;
}

export type Phase = "Power" | "Cruise" | "Coast" | "Brake";

export interface ProfilePoint {
  s_m: number;
  v_kmh: number;
  t_s: number;
  vmax_kmh: number;
  grade_permil: number;
  phase: Phase;
}

export interface SectionTime {
  from_m: number;
  to_m: number;
  run_ms: number | null;
  arrive_ms: number | null;
  depart_ms: number | null;
  max_kmh: number;
}

export interface RunResult {
  sections: SectionTime[];
  profile: ProfilePoint[];
  total_ms: number | null;
  length_m: number;
  max_grade_permil: number;
  train_length_m: number;
}

export interface RunView {
  result: RunResult;
  summary: TrainSummary;
  warnings: string[];
  consist_name: string;
  line_name: string;
  /** 車両が入れない線路（建築限界・軸重など、FT-009） */
  restrictions?: { segment: number; message: string }[];
  propelling?: boolean;
}

// ---- 機回し（FT-009） ----

export interface RunaroundInput {
  consist_id: number;
  /** 到着線（列車が止まっている線路） */
  arrival: number;
  /** 機回し線 */
  runaround: number;
  /** a 端から b 端へ進んで到着した */
  a_to_b: boolean;
}

export interface RunaroundStep {
  label: string;
  kind: "work" | "route" | "move";
  time_s: number;
  distance_m: number;
}

export interface RunaroundView {
  steps: RunaroundStep[];
  total_s: number;
  loco_length_m: number;
  cars_length_m: number;
  warnings: string[];
}

// ---- 駅と配線（M3：T-201〜T-204・FT-003） ----

export interface StationView {
  id: number;
  name: string;
  kind: string;
  kind_label: string;
  area: [number, number][];
  tracks: number;
}

/** 配線図：x は駅の軸に沿った距離 [m]、lane は線間（4m）単位の段（左が正） */
/** 配線図の線路（横位置・段の折れ線） */
export interface SchematicSeg {
  id: number;
  points: [number, number][];
}

export interface SchematicLayout {
  segs: SchematicSeg[];
  switches: { id: number; x: number; lane: number }[];
  x_min: number;
  x_max: number;
  lane_min: number;
  lane_max: number;
}

export interface TrackView {
  id: number;
  length_m: number;
  class: string;
  number: string;
  uses: string[];
  priority: number;
  ends: [string, string];
  default_effective_len_m: number;
  parallel: boolean;
}

export interface SwitchInfo {
  number: number;
  hand: "left" | "right" | "symmetric";
  lead_len_m: number;
  default_speed_kmh: number;
  speed_override_kmh: number | null;
}

export interface SwitchView {
  node: number;
  info: SwitchInfo;
  hand_label: string;
  speed_kmh: number;
  /** 先端・定位・反位の線路 */
  legs: number[];
}

export interface PlatformView {
  id: number;
  station: number;
  segment: number;
  from_m: number;
  to_m: number;
  side: "left" | "right";
  group: string;
  effective_len_m: number;
}

export interface StationDetail {
  station: StationView;
  layout: SchematicLayout;
  tracks: TrackView[];
  switches: SwitchView[];
  platforms: PlatformView[];
}

/** 貨物駅の区画（FT-401） */
export type ZoneKind = "yard" | "siding" | "container";

/** 線路の上の範囲（a 端からの距離） */
export interface TrackSpan {
  segment: number;
  from_m: number;
  to_m: number;
}

export interface SiteLink {
  id: number;
  name: string;
  recipe_name: string;
  distance_m: number;
}

export interface SpotView extends TrackSpan {
  id: number;
  name: string;
  track: string;
  /** 選んだ拠点（自動なら null） */
  chosen: number | null;
  site: SiteLink | null;
  near: SiteLink[];
  issues: string[];
}

export interface DockView {
  id: number;
  name: string;
  tracks: TrackSpan[];
  track_names: string[];
  es: boolean;
  issues: string[];
}

export interface FacilityView {
  station: number;
  zones: {
    kind: ZoneKind;
    label: string;
    count: number;
    cars: number;
    tracks: {
      segment: number;
      number: string;
      uses: string[];
      length_m: number;
      effective_len_m: number;
      reachable: boolean;
    }[];
  }[];
  spots: SpotView[];
  docks: DockView[];
  /** 荷役区間・ホームを置ける線路 */
  tracks: {
    segment: number;
    name: string;
    length_m: number;
    outside: boolean;
    usable: TrackSpan | null;
  }[];
  catchment: SiteLink[];
  catchment_total: number;
  catchment_km: number;
}

export interface FacilityLine {
  kind: "spot" | "dock";
  id: number;
  station: number;
  name: string;
  coords: [number, number][];
}

export interface ZoneInput extends TrackSpan {
  station: number;
  kind: ZoneKind;
  side: "auto" | "left" | "right";
  tracks: number;
  ends: "both" | "start" | "end";
  prefix: string;
}

export interface SpotInput extends TrackSpan {
  id: number | null;
  station: number;
  name: string;
  site: number | null;
}

export interface DockInput {
  id: number | null;
  station: number;
  name: string;
  tracks: TrackSpan[];
}

export interface StationInput {
  id: number | null;
  name: string;
  kind: string;
  area: [number, number][];
}

export interface RoleInput {
  segment: number;
  number: string;
  uses: string[];
  class: string;
}

export interface PlatformInput {
  id: number | null;
  station: number;
  segment: number;
  from_m: number;
  to_m: number;
  side: "left" | "right";
  group: string;
  /** null なら既定値（両端の分岐器の支障限界を除く） */
  effective_len_m: number | null;
}

export interface AddTrackInput {
  segment: number;
  from_m: number;
  to_m: number;
  side: "left" | "right";
  spacing_m: number;
  number: number;
  /** both・start・end */
  ends: string;
  class: string;
  name: string;
}

// ---- 配線テンプレート・配線能力・留置線（M3：T-205・T-206・T-213） ----

export interface TemplateView {
  id: string;
  name: string;
  description: string;
  /** single（単線）・double（複線）・any・terminal（線路の終端がある駅） */
  need: "single" | "double" | "any" | "terminal";
  min_len_m: number;
  kind: string | null;
}

export interface CrossCap {
  possible: boolean;
  simultaneous: boolean;
  through_track: boolean;
  pairs: [number, number][];
}

export interface OvertakeCap {
  wait: number;
  /** 通過側の制限速度（null は分岐器の制限なし） */
  pass_speed_kmh: number | null;
}

export interface Capability {
  train_len_m: number;
  entries_a: number;
  entries_b: number;
  /** 交換（複線などでは null） */
  cross: CrossCap | null;
  overtake_ab: OvertakeCap | null;
  overtake_ba: OvertakeCap | null;
  turnback_a: number | null;
  turnback_b: number | null;
}

export interface StablingTrackView {
  segment: number;
  number: string;
  effective_len_m: number;
  capacity: number;
  access: "one_end" | "both_ends";
}

export interface CapabilityView {
  capability: Capability;
  yard: {
    arrival_departure: number;
    classification: number;
    classification_cars: number;
    stabling: StablingTrackView[];
  };
}

export interface Stabled {
  name: string;
  length_m: number;
  depart_order: number;
}

export interface StablingInput {
  tracks: { segment: number; consists: Stabled[] }[];
}

export interface StablingResult {
  segment: number;
  number: string;
  effective_len_m: number;
  used_m: number;
  issues: string[];
}

// ---- 軌道回路・信号機（M3：T-207・T-208） ----

/** 現示体系（3〜6 現示） */
export type AspectSet = "3" | "4" | "5" | "6";
/** 信号機の種別 */
export type SignalKindCode = "home" | "starting" | "block" | "distant" | "repeater" | "shunt";

export interface JointView {
  id: number;
  segment: number;
  at_m: number;
  /** auto：自動、pinned：手動 */
  origin: string;
  lon: number;
  lat: number;
}

export interface SignalView {
  id: number;
  name: string;
  kind: SignalKindCode;
  kind_label: string;
  segment: number;
  at_m: number;
  /** 列車の進む向き（ab：線路の a 端から b 端へ） */
  dir: "ab" | "ba";
  aspects: AspectSet;
  origin: string;
  station: number | null;
  lon: number;
  lat: number;
  bearing_deg: number;
  /** 停止信号から手前へ並ぶときの現示の例 */
  chain: string[];
}

export interface TvdView {
  index: number;
  name: string;
  length_m: number;
  pieces: { segment: number; from_m: number; to_m: number }[];
  nodes: number[];
}

export interface SignalIssue {
  kind: "cover" | "spacing" | "fouling" | "no_joint";
  error: boolean;
  message: string;
  signals: number[];
  joints: number[];
  suggest_kmh: number | null;
}

export interface SignallingView {
  joints: JointView[];
  signals: SignalView[];
  tvds: TvdView[];
  issues: SignalIssue[];
  removed: number;
}

export interface GenerateResult {
  signals: number;
  joints: number;
  replaced: number;
}

export interface AddSignalInput {
  segment: number;
  at_m: number;
  dir: "ab" | "ba";
  kind: SignalKindCode;
  aspects?: AspectSet;
  name?: string;
}

export interface UpdateSignalInput {
  id: number;
  name?: string;
  kind?: SignalKindCode;
  at_m?: number;
  dir?: "ab" | "ba";
  aspects?: AspectSet;
}

// ---- 進路・連動（M3：T-209・T-210） ----

export interface SpanView {
  segment: number;
  from_m: number;
  to_m: number;
  dir: "ab" | "ba";
}

export interface PointView {
  node: number;
  pos: "normal" | "reverse";
}

export interface RouteView {
  index: number;
  name: string;
  entry: number;
  exit: number | null;
  /** main：列車進路、shunt：入換進路 */
  kind: "main" | "shunt";
  length_m: number;
  speed_kmh: number;
  diverging: boolean;
  short_overlap: boolean;
  path: SpanView[];
  overlap: SpanView[];
  points: PointView[];
  flank: PointView[];
  tvds: string[];
  overlap_tvds: string[];
  stations: number[];
  conflicts: { route: number; reasons: string[] }[];
  /** 通る駅間区間と閉塞方式（「A駅〜B駅（単線自動閉塞）」） */
  block: string | null;
}

export interface RoutesView {
  routes: RouteView[];
}

export interface TryResult {
  route: number;
  ok: boolean;
  state: string;
  proceed: boolean;
  message: string;
}

export interface SelfCheck {
  routes: number;
  steps: number;
  entries: number;
  completions: number;
  requests_ok: number;
  requests_refused: number;
}

// ---- 閉塞方式（M3：T-211） ----

export type BlockMethodCode = "auto" | "single_auto" | "single_one" | "token" | "moving";

export interface SectionView {
  index: number;
  /** 区間の目印（方式の設定に使う） */
  key: number;
  name: string;
  stations: number[];
  length_m: number;
  double: boolean;
  /** 複線の線の向き */
  direction: string | null;
  method: BlockMethodCode;
  method_label: string;
  /** 方式を設定しているか（していなければ既定） */
  configured: boolean;
  default_method: BlockMethodCode;
  exchange_s: number;
  headway: string;
  options: { code: BlockMethodCode; label: string }[];
  segments: number[];
}

export interface SetBlockInput {
  key: number;
  /** なしで既定に戻す */
  method?: BlockMethodCode | null;
  exchange_s?: number;
}
