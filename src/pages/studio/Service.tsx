// Whether the generator of the form answers, with the buttons that start and
// stop a ComfyUI or Forge installed on this computer. Nothing is shown for a
// generator that is not a program of this computer.

import { api } from "../../api";
import { useApp } from "../../app/context";
import { toneOf, useGeneratorService } from "../../components/ServiceMark";
import { useT } from "../../i18n";
import type { GenerationProvider } from "../../types";
import { Button, Tag } from "../../ui";

export function ServiceStatus({
  provider,
  onReady,
}: {
  provider: GenerationProvider;
  /** The generator began to answer: its lists can be asked for again. */
  onReady: () => void;
}) {
  const { t, td } = useT();
  const { navigate } = useApp();
  const { service, busy, act } = useGeneratorService(provider, onReady);

  if (!service) {
    return null;
  }
  const app = service.app;

  return (
    <div className="studio-service">
      <Tag tone={toneOf(service.state)}>
        {td(`ai.provider.${provider}`)} · {td(`studio.service.${service.state}`)}
      </Tag>
      {service.state === "stopped" && app !== "" ? (
        <Button small variant="primary" disabled={busy} onClick={() => act(api.appsStart(app))}>
          {t("ai.apps.start")}
        </Button>
      ) : null}
      {service.ours && app !== "" && (service.state === "ready" || service.state === "starting") ? (
        <Button small disabled={busy} onClick={() => act(api.appsStop(app))}>
          {t("ai.apps.stop")}
        </Button>
      ) : null}
      {service.state === "missing" ? (
        <Button small onClick={() => navigate("ai")}>
          {t("studio.setUp")}
        </Button>
      ) : null}
    </div>
  );
}
