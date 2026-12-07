import type { ReactNode } from "react";

export interface ModeDef {
  id: string;
  label: string;
  /** 1文字の記号（アイコンの代わり） */
  glyph: string;
  /** どのマイルストーンで実装するか（未実装の表示用） */
  milestone?: string;
}

interface Props {
  title: string;
  modes: readonly ModeDef[];
  current: string;
  onSelect: (id: string) => void;
  toolbar?: ReactNode;
  right?: ReactNode;
  dock?: ReactNode;
  status?: ReactNode;
  /** 地図の出典（常時表示、MAP-003） */
  attribution?: ReactNode;
  children: ReactNode;
}

/** 画面骨格：左モードバー・中央ビュー・右属性パネル・下ドック・状態バー（09章、F10 冒頭）。 */
export function AppShell(p: Props) {
  return (
    <div className="kr-shell">
      <header className="kr-top">
        <span className="kr-title">{p.title}</span>
        <div className="kr-toolbar">{p.toolbar}</div>
      </header>
      <nav className="kr-modes" aria-label="モード">
        {p.modes.map((m) => (
          <button
            key={m.id}
            type="button"
            className={m.id === p.current ? "kr-mode is-active" : "kr-mode"}
            aria-current={m.id === p.current ? "page" : undefined}
            title={m.milestone ? `${m.label}（${m.milestone}で実装）` : m.label}
            onClick={() => p.onSelect(m.id)}
          >
            <span className="kr-glyph" aria-hidden>
              {m.glyph}
            </span>
            <span className="kr-mode-label">{m.label}</span>
          </button>
        ))}
      </nav>
      <main className="kr-center">{p.children}</main>
      <aside className="kr-right" aria-label="属性">
        {p.right}
      </aside>
      <section className="kr-dock" aria-label="下ドック">
        {p.dock}
      </section>
      <footer className="kr-status">
        <div>{p.status}</div>
        <div className="kr-attribution">{p.attribution}</div>
      </footer>
    </div>
  );
}
