// What the generator chosen in the form still needs before it can draw,
// and the way to give it that without leaving the form. The form itself
// stays on the screen, so another generator can be chosen at once.

import { useEffect, useState } from "react";
import { api } from "../../api";
import { useApp } from "../../app/context";
import { useT } from "../../i18n";
import { formatBytes } from "../../lib/format";
import { IDEOGRAM_URL, hostOf } from "../../lib/generation";
import type { AiStatus, ComponentStatus, GenerationProvider } from "../../types";
import { Button } from "../../ui";
import { HostKey, LoadState, installJob } from "../ai/Loads";

/** What a generator lacks: nothing, a choice, its engine, a model, the consent to leave this computer, an address, a key. */
export type GeneratorLack = "" | "choose" | "engine" | "model" | "cloudOff" | "endpoint" | "key";

/** The engine of the built-in generator among the components. */
function engineOf(ai: AiStatus): ComponentStatus | undefined {
  return ai.components.find((item) => item.kind === "generator");
}

/** The host a key of the generator is stored for. */
function hostFor(ai: AiStatus, provider: GenerationProvider): string {
  const generation = ai.settings.generation;
  switch (provider) {
    case "cloud":
      return hostOf(generation.cloud.url);
    case "ideogram":
      return hostOf(generation.ideogram.url.trim() === "" ? IDEOGRAM_URL : generation.ideogram.url);
    case "none":
    case "comfy":
    case "forge":
    case "sdCpp":
      return "";
    default: {
      const unreachable: never = provider;
      return unreachable;
    }
  }
}

/**
 * What the generator of the form lacks. A server of ComfyUI or Forge that
 * does not answer is told by its own mark at the head of the form.
 */
export function useGeneratorLack(ai: AiStatus | null, provider: GenerationProvider, model: string): GeneratorLack {
  // Whether the key of Ideogram is stored; unknown until the store answers.
  const [keyed, setKeyed] = useState<boolean | null>(null);
  const host = ai && provider === "ideogram" ? hostFor(ai, provider) : "";

  useEffect(() => {
    if (host === "") {
      setKeyed(null);
      return;
    }
    let alive = true;
    api
      .aiKeyHas(host)
      .then((has) => alive && setKeyed(has))
      .catch(() => alive && setKeyed(null));
    return () => {
      alive = false;
    };
    // The status is read again whenever a key is stored or removed.
  }, [host, ai]);

  if (!ai) {
    return "";
  }
  const generation = ai.settings.generation;
  switch (provider) {
    case "none":
      return "choose";
    case "comfy":
    case "forge":
      return "";
    case "sdCpp":
      if (!ai.components.some((item) => item.kind === "generator" && item.installed)) {
        return "engine";
      }
      return (model || generation.sdcppModel).trim() === "" ? "model" : "";
    case "cloud":
      if (generation.cloud.url.trim() === "" || (model || generation.cloud.model).trim() === "") {
        return "endpoint";
      }
      return ai.settings.allowCloud ? "" : "cloudOff";
    case "ideogram":
      if (!ai.settings.allowCloud) {
        return "cloudOff";
      }
      return keyed === false ? "key" : "";
    default: {
      const unreachable: never = provider;
      return unreachable;
    }
  }
}

export function GeneratorSetup({
  lack,
  provider,
  onModel,
}: {
  lack: GeneratorLack;
  provider: GenerationProvider;
  /** A file of a model was chosen for the built-in generator. */
  onModel: (path: string) => void;
}) {
  const { t, td } = useT();
  const { ai, jobs, navigate, confirm, refreshAi, showError } = useApp();
  if (!ai || lack === "") {
    return null;
  }
  const name = td(`ai.provider.${provider}`);
  const setUp = (
    <Button small onClick={() => navigate("ai")}>
      {t("studio.setUp")}
    </Button>
  );

  /** Switches the outside services on, with the consent the page of models asks for. */
  const allowCloud = async () => {
    const agreed = await confirm({
      title: t("ai.allowCloudTitle"),
      text: t("ai.allowCloudText", { host: hostFor(ai, provider) }),
      confirmLabel: t("ai.allowCloudYes"),
    });
    if (!agreed) {
      return;
    }
    try {
      await api.aiSettingsSet({ ...ai.settings, allowCloud: true });
      refreshAi();
    } catch (error) {
      showError(error);
    }
  };

  const pickModel = async () => {
    const chosen = await api.pickFile(t("ai.checkpoint"), ["safetensors", "gguf", "ckpt"]);
    if (chosen) {
      onModel(chosen);
    }
  };

  const body = () => {
    switch (lack) {
      case "choose":
        return (
          <>
            <p>{t("studio.lack.choose")}</p>
            <div className="lack-actions">{setUp}</div>
          </>
        );
      case "engine": {
        const engine = engineOf(ai);
        const job = engine ? installJob(jobs, engine.id) : undefined;
        return (
          <>
            <p>{t("studio.lack.engine", { name: engine?.name ?? name, size: engine ? formatBytes(engine.bytes) : "" })}</p>
            {job ? (
              <LoadState job={job} />
            ) : (
              <div className="lack-actions">
                {engine ? (
                  <Button small variant="primary" onClick={() => api.componentInstall(engine.id).catch(showError)}>
                    {t("ai.install")}
                  </Button>
                ) : null}
                {setUp}
              </div>
            )}
          </>
        );
      }
      case "model":
        return (
          <>
            <p>{t("studio.lack.model")}</p>
            <div className="lack-actions">
              <Button small variant="primary" onClick={() => void pickModel()}>
                {t("studio.lack.pickModel")}
              </Button>
              {setUp}
            </div>
          </>
        );
      case "cloudOff":
        return (
          <>
            <p>{t("studio.video.needCloud", { name })}</p>
            <div className="lack-actions">
              <Button small variant="primary" onClick={() => void allowCloud()}>
                {t("ai.allowCloudYes")}
              </Button>
            </div>
          </>
        );
      case "endpoint":
        return (
          <>
            <p>{t("studio.lack.endpoint")}</p>
            <div className="lack-actions">{setUp}</div>
          </>
        );
      case "key":
        return (
          <>
            <p>{t("studio.lack.key", { name })}</p>
            <HostKey host={hostFor(ai, provider)} onChange={() => refreshAi()} />
          </>
        );
      default: {
        const unreachable: never = lack;
        return unreachable;
      }
    }
  };

  return (
    <div className="lack" role="status">
      {body()}
    </div>
  );
}
