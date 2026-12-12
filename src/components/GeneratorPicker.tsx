// The generator and its model, shared by the studio and the steps that draw
// with a generator.
// An empty provider means "whatever the settings say".

import { useEffect, useState } from "react";
import { api } from "../api";
import { useApp } from "../app/context";
import { useT } from "../i18n";
import { isMac } from "../lib/platform";
import type { GenerationModel, GenerationProvider } from "../types";
import { Button, Field, Select } from "../ui";
import { ServiceMark } from "./ServiceMark";

const PROVIDERS: readonly GenerationProvider[] = ["comfy", "forge", "sdCpp", "cloud", "ideogram"];

export function GeneratorPicker({
  provider,
  model,
  allowDefault,
  refresh = 0,
  service = false,
  lockModel = false,
  onReady,
  onChange,
}: {
  provider: GenerationProvider | "";
  model: string;
  /** The step can stay on the generator from the settings. */
  allowDefault?: boolean;
  /** A new value asks the generator for its models again. */
  refresh?: number;
  /** A mark beside the generator, with start and stop when this computer can do them. */
  service?: boolean;
  /** The chosen ComfyUI template has a model of its own. */
  lockModel?: boolean;
  /** The chosen generator began to answer. */
  onReady?: () => void;
  onChange: (provider: GenerationProvider | "", model: string) => void;
}) {
  const { t, td } = useT();
  const { ai } = useApp();
  const [models, setModels] = useState<GenerationModel[]>([]);
  const [listed, setListed] = useState(true);
  const [busy, setBusy] = useState(false);
  const selectable = listed && !lockModel;

  const load = (next: GenerationProvider | "") => {
    if (next === "" || next === "none") {
      setModels([]);
      setListed(true);
      return;
    }
    setBusy(true);
    api
      .generationModels(next)
      .then((list) => {
        setModels(list.models);
        setListed(list.selectable);
      })
      .catch(() => {
        setModels([]);
        setListed(true);
      })
      .finally(() => setBusy(false));
  };

  useEffect(() => {
    load(provider);
  }, [provider, refresh]);

  const providerOptions = [
    ...(allowDefault ? [{ value: "" as const, label: t("op.editModelDefault") }] : []),
    // No generator is chosen yet: the list says so until one is.
    ...(provider === "none" ? [{ value: "none" as const, label: t("studio.providerChoose") }] : []),
    ...PROVIDERS.filter((value) => value !== "forge" || !isMac()).map((value) => ({
      value,
      label: td(`ai.provider.${value}`),
    })),
  ];

  const modelOptions = [
    { value: "", label: selectable ? t("studio.modelCurrent") : t("studio.modelLocked") },
    ...models.map((item) => ({ value: item.id, label: item.name })),
  ];

  return (
    <>
      <Field label={t("studio.provider")}>
        <Select
          value={provider}
          options={providerOptions}
          onChange={(next) => {
            onChange(next, "");
          }}
        />
        {service ? (
          <ServiceMark provider={provider === "" ? (ai?.settings.generation.provider ?? "none") : provider} onReady={onReady} />
        ) : null}
      </Field>
      <Field label={t("studio.model")} hint={selectable ? undefined : t("studio.modelLockedHint")}>
        <Select
          value={models.some((item) => item.id === model) ? model : ""}
          options={modelOptions}
          disabled={provider === "" || provider === "none" || !selectable || busy}
          onChange={(next) => onChange(provider, next)}
        />
        <Button small disabled={provider === "" || provider === "none" || busy} onClick={() => load(provider)}>
          {t("studio.refreshModels")}
        </Button>
      </Field>
    </>
  );
}
