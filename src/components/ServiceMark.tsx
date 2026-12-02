// Whether a ComfyUI or Forge answers, and the start and stop the studio and
// the steps share. A generator that is not a program of this computer is left out.

import { useEffect, useRef, useState } from "react";
import { api } from "../api";
import { useAppEvent } from "../api/events";
import { useApp } from "../app/context";
import { useT } from "../i18n";
import { takesTuning } from "../lib/generation";
import type { GenerationProvider, GeneratorService, ServiceState } from "../types";
import { IconButton } from "../ui";
import { OpenIcon, PlayIcon, StopIcon } from "../ui/icons";

/** How often the address is asked, in milliseconds. */
const WAITING = 1500;
const IDLE = 8000;

export function toneOf(state: ServiceState): "plain" | "ok" | "warning" | "danger" {
  switch (state) {
    case "ready":
      return "ok";
    case "starting":
      return "warning";
    case "stopped":
    case "remote":
      return "plain";
    case "missing":
      return "danger";
    default: {
      const unreachable: never = state;
      return unreachable;
    }
  }
}

/** The generator's answer, asked again while it is starting. `remote` is reported as nothing. */
export function useGeneratorService(provider: GenerationProvider, onReady?: () => void) {
  const { showError } = useApp();
  const [service, setService] = useState<GeneratorService | null>(null);
  const [busy, setBusy] = useState(false);
  const previous = useRef<ServiceState | null>(null);
  const ready = useRef(onReady);
  ready.current = onReady;
  const shown = useRef(provider);
  shown.current = provider;
  const local = takesTuning(provider);

  const ask = () => {
    if (!local) {
      return;
    }
    api
      .generatorStatus(provider)
      .then((next) => {
        if (shown.current !== provider) {
          // An answer about the generator that was chosen before.
          return;
        }
        if (previous.current !== null && previous.current !== "ready" && next.state === "ready") {
          ready.current?.();
        }
        previous.current = next.state;
        setService(next);
      })
      .catch(() => setService(null));
  };

  const state = service?.state ?? null;
  useEffect(() => {
    if (!local) {
      previous.current = null;
      setService(null);
      return;
    }
    if (state === null) {
      ask();
    }
    const timer = window.setInterval(ask, state === "starting" ? WAITING : IDLE);
    return () => window.clearInterval(timer);
    // The pace follows the state; `ask` reads nothing but the provider.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [provider, local, state]);
  useEffect(() => {
    previous.current = null;
    setService(null);
  }, [provider]);
  useAppEvent("ai:changed", ask);

  const act = (work: Promise<void>) => {
    setBusy(true);
    work.catch(showError).finally(() => {
      setBusy(false);
      ask();
    });
  };

  return {
    service: local && service && service.state !== "remote" ? service : null,
    busy,
    act,
  };
}

/** A coloured mark for the step column, with start and stop when this computer can do them. */
export function ServiceMark({ provider, onReady }: { provider: GenerationProvider; onReady?: () => void }) {
  const { t, td } = useT();
  const { navigate } = useApp();
  const { service, busy, act } = useGeneratorService(provider, onReady);
  if (!service) {
    return null;
  }
  const app = service.app;
  const label = `${td(`ai.provider.${provider}`)} · ${td(`studio.service.${service.state}`)}`;

  return (
    <span className="service-mark">
      <span className={`service-dot service-dot-${toneOf(service.state)}`} title={label} role="img" aria-label={label} />
      {service.state === "stopped" && app !== "" ? (
        <IconButton label={t("ai.apps.start")} variant="primary" disabled={busy} onClick={() => act(api.appsStart(app))}>
          <PlayIcon />
        </IconButton>
      ) : null}
      {service.ours && app !== "" && (service.state === "ready" || service.state === "starting") ? (
        <IconButton label={t("ai.apps.stop")} disabled={busy} onClick={() => act(api.appsStop(app))}>
          <StopIcon />
        </IconButton>
      ) : null}
      {service.state === "missing" ? (
        <IconButton label={t("studio.setUp")} onClick={() => navigate("ai")}>
          <OpenIcon />
        </IconButton>
      ) : null}
    </span>
  );
}
