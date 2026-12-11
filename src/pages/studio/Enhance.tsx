// A clip made better: sharper with the upscaler of PixelIt or with SeedVR2
// in ComfyUI, smoother with RIFE in ComfyUI. Sharpness always comes first.

import { useCallback, useEffect, useState } from "react";
import { api } from "../../api";
import { useAppEvent } from "../../api/events";
import { useApp } from "../../app/context";
import { JobRow } from "../../components/JobsPanel";
import { useT } from "../../i18n";
import { formatBytes } from "../../lib/format";
import type { EnhanceChoice, EnhanceRequest, EnhanceWay, GeneratedRecord } from "../../types";
import { Button, Checkbox, Field, Modal, Segmented } from "../../ui";
import { LoadState, installJob } from "../ai/Loads";

export function EnhanceDialog({
  file,
  onClose,
  onDone,
}: {
  file: string;
  onClose: () => void;
  /** The better clip is in the history. */
  onDone: (record: GeneratedRecord) => void;
}) {
  const { t } = useT();
  const { ai, jobs, jobResult, navigate, showError, withCloud } = useApp();
  const [choice, setChoice] = useState<EnhanceChoice | null>(null);
  const [sharp, setSharp] = useState(true);
  const [smooth, setSmooth] = useState(false);
  const [way, setWay] = useState<EnhanceWay>("builtin");
  const [jobId, setJobId] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const [loading, setLoading] = useState(false);

  const reload = useCallback(() => {
    api
      .videoEnhanceOptions()
      .then(setChoice)
      .catch(() => setChoice(null));
  }, []);
  useEffect(reload, [reload]);
  useAppEvent("ai:changed", reload);
  useAppEvent("templates:changed", reload);

  const comfy = choice?.comfy ?? false;
  // Smoothness is the work of ComfyUI, and it takes the sharpness along.
  const used: EnhanceWay = comfy && (smooth || way === "comfy") ? "comfy" : "builtin";
  const needs = used === "builtin" && sharp ? (choice?.needs ?? []) : [];
  const load = needs.map((id) => installJob(jobs, id)).find((item) => item !== undefined);
  const job = jobId === null ? undefined : jobs.find((item) => item.id === jobId);
  const names = needs.map((id) => ai?.components.find((item) => item.id === id)?.name ?? id).join(", ");

  const install = async () => {
    setLoading(true);
    try {
      for (const id of needs) {
        await jobResult(await api.componentInstall(id));
      }
      reload();
    } catch (error) {
      showError(error);
    } finally {
      setLoading(false);
    }
  };

  const run = async () => {
    const request: EnhanceRequest = { file, sharp, smooth: smooth && comfy, way: used };
    setBusy(true);
    try {
      const id = await withCloud((confirmed) => api.videoEnhance(request, confirmed));
      setJobId(id);
      onDone(await jobResult<GeneratedRecord>(id));
    } catch (error) {
      showError(error);
    } finally {
      setBusy(false);
      setJobId(null);
    }
  };

  const nothing = !sharp && !(smooth && comfy);

  return (
    <Modal
      title={t("studio.enhance.title")}
      onClose={onClose}
      closeLabel={t("common.close")}
      footer={
        <Button variant="primary" disabled={busy || loading || nothing || needs.length > 0 || choice === null} onClick={() => void run()}>
          {busy ? t("common.working") : t("studio.enhance.open")}
        </Button>
      }
    >
      <Field label="" hint={used === "comfy" ? t("studio.enhance.sharpComfy") : t("studio.enhance.sharpBuiltin")}>
        <Checkbox checked={sharp} onChange={setSharp} label={t("studio.enhance.sharp")} disabled={busy} />
      </Field>
      <Field label="" hint={comfy ? t("studio.enhance.smoothHint") : t("studio.enhance.smoothNeedsKit")}>
        <Checkbox checked={smooth && comfy} onChange={setSmooth} label={t("studio.enhance.smooth")} disabled={busy || !comfy} />
        {comfy ? null : (
          <Button small onClick={() => navigate("ai")}>
            {t("studio.video.openKits")}
          </Button>
        )}
      </Field>
      {comfy && sharp && !smooth ? (
        <Field label={t("studio.enhance.way")}>
          <Segmented
            value={way}
            options={[
              // The names of the models, the same in every language.
              { value: "builtin", label: "Real-ESRGAN" },
              { value: "comfy", label: "SeedVR2 · ComfyUI" },
            ]}
            onChange={setWay}
            disabled={busy}
          />
        </Field>
      ) : null}
      {needs.length > 0 ? (
        <Field label="" hint={t("studio.enhance.needs", { names })}>
          {load ? (
            <LoadState job={load} />
          ) : (
            <Button small variant="primary" disabled={loading} onClick={() => void install()}>
              {t("studio.enhance.download", { size: formatBytes(choice?.needsBytes ?? 0) })}
            </Button>
          )}
        </Field>
      ) : null}
      {used === "comfy" && choice?.remote ? <p className="tool-text">{t("studio.enhance.remote")}</p> : null}
      <p className="tool-text">{t("studio.enhance.keeps")}</p>
      {job ? <JobRow job={job} /> : null}
    </Modal>
  );
}
