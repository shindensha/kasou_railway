import { create } from "zustand";
import type { AppInfo, ProjectInfo } from "./ipc";
import type { FatalInfo } from "@kasou/ui-core";

// UI の一時状態だけを持つ（正本は Rust 側、02章 §1）。
interface AppState {
  info: AppInfo | null;
  project: ProjectInfo | null;
  fatal: FatalInfo | null;
  setInfo: (i: AppInfo) => void;
  setProject: (p: ProjectInfo | null) => void;
  setFatal: (f: FatalInfo | null) => void;
}

export const useApp = create<AppState>((set) => ({
  info: null,
  project: null,
  fatal: null,
  setInfo: (info) => set({ info }),
  setProject: (project) => set({ project }),
  setFatal: (fatal) => set({ fatal }),
}));
