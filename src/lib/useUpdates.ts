import { useCallback, useEffect, useState } from "react";
import type { UpdateStatus } from "../types";
import { api, listenUpdateStatus } from "./tauri";

type Notify = (msg: string, isError?: boolean) => void;

export interface Updates {
  status: UpdateStatus | null;
  check: () => Promise<void>;
  install: () => Promise<void>;
}

/** The app-wide update state, owned by the backend and shared by every window. */
export function useUpdates(notify: Notify): Updates {
  const [status, setStatus] = useState<UpdateStatus | null>(null);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    listenUpdateStatus(setStatus).then((fn) => {
      if (disposed) {
        fn();
        return;
      }
      unlisten = fn;
      // After subscribing, so a change in between is not missed.
      api.getUpdateStatus().then(setStatus).catch(() => {});
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  const check = useCallback(async () => {
    try {
      const next = await api.checkForUpdates();
      setStatus(next);
      if (next.error) notify(next.error, true);
    } catch (err) {
      notify(String(err), true);
    }
  }, [notify]);

  const install = useCallback(async () => {
    try {
      await api.installUpdate();
    } catch (err) {
      notify(String(err), true);
    }
  }, [notify]);

  return { status, check, install };
}
