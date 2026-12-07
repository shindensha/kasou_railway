import { useEffect } from "react";
import { HashRouter, Navigate, Route, Routes } from "react-router-dom";
import { listen } from "@tauri-apps/api/event";
import { ErrorDialog, ToastHost, toast, formatApiError, type ApiError } from "@kasou/ui-core";
import { api } from "./ipc";
import { useApp } from "./store";
import { Home } from "./pages/Home";
import { Workspace } from "./pages/Workspace";
import { Diagnostics } from "./pages/Diagnostics";

interface FatalPayload {
  message: string;
  location: string | null;
  crash_file: string | null;
}

export function App() {
  const { setInfo, setProject, fatal, setFatal } = useApp();

  useEffect(() => {
    api.appInfo().then(setInfo, (e: ApiError) => toast.error(formatApiError(e)));
    api.projectCurrent().then(setProject, () => undefined);
    // Rust 側の panic（rail-app-support の panic hook）から通知を受ける
    const un = listen<FatalPayload>("app://fatal", (ev) =>
      setFatal({ message: ev.payload.message, location: ev.payload.location, crashFile: ev.payload.crash_file }),
    );
    return () => {
      void un.then((f) => f());
    };
  }, [setInfo, setProject, setFatal]);

  return (
    <HashRouter>
      <Routes>
        <Route path="/" element={<Home />} />
        <Route path="/ws/:mode" element={<Workspace />} />
        <Route path="/ws" element={<Navigate to="/ws/industry" replace />} />
        <Route path="/diagnostics" element={<Diagnostics />} />
        <Route path="*" element={<Navigate to="/" replace />} />
      </Routes>
      <ToastHost />
      <ErrorDialog
        info={fatal}
        onOpenLogs={() => void api.openLogDir().catch((e: ApiError) => toast.error(formatApiError(e)))}
        onClose={() => setFatal(null)}
      />
    </HashRouter>
  );
}
