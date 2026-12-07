export interface FatalInfo {
  message: string;
  location?: string | null;
  crashFile?: string | null;
}

interface Props {
  info: FatalInfo | null;
  onOpenLogs?: () => void;
  onClose: () => void;
}

/** 致命的エラーのダイアログ（02章 §7）。保存を試みた後に表示し、ログフォルダを開ける。外部送信はしない。 */
export function ErrorDialog({ info, onOpenLogs, onClose }: Props) {
  if (!info) return null;
  return (
    <div className="kr-modal-backdrop" role="presentation">
      <div className="kr-modal" role="alertdialog" aria-modal="true" aria-labelledby="kr-fatal-title">
        <h2 id="kr-fatal-title">問題が発生しました</h2>
        <p>予期しないエラーが起きました。念のため、プロジェクトを保存してからアプリを再起動してください。</p>
        <pre className="kr-fatal-msg">{info.message}</pre>
        {info.location ? <p className="kr-muted">発生場所：{info.location}</p> : null}
        {info.crashFile ? <p className="kr-muted">記録ファイル：{info.crashFile}</p> : null}
        <p className="kr-muted">この記録はお使いのパソコンにだけ保存され、外部には送信されません。</p>
        <div className="kr-modal-actions">
          {onOpenLogs ? (
            <button type="button" onClick={onOpenLogs}>
              ログフォルダを開く
            </button>
          ) : null}
          <button type="button" className="kr-primary" onClick={onClose}>
            閉じる
          </button>
        </div>
      </div>
    </div>
  );
}
