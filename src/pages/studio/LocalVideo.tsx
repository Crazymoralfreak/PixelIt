// Local video in one step: the engine for the video card of this computer,
// FFmpeg and the lightest kit of models, installed by one job.

import { useCallback, useEffect, useState } from "react";
import { api } from "../../api";
import { useAppEvent } from "../../api/events";
import { useApp } from "../../app/context";
import { useT } from "../../i18n";
import { formatBytes } from "../../lib/format";
import type { VideoSetup } from "../../types";
import { Button, Field } from "../../ui";
import { KitsHome, useKits } from "../ai/Kits";
import { LoadState, installJob } from "../ai/Loads";

export function LocalVideo() {
  const { t, error } = useT();
  const { ai, jobs, navigate, showError } = useApp();
  const [setup, setSetup] = useState<VideoSetup | null>(null);
  const reload = useCallback(() => {
    api
      .videoSetup()
      .then(setSetup)
      .catch(() => setSetup(null));
  }, []);
  useEffect(reload, [reload]);
  useAppEvent("ai:changed", reload);

  const kits = useKits();
  const title = t("native.job.videoSetup");
  const job = installJob(jobs, title);
  const last = jobs.filter((item) => item.kind === "install" && item.title === title).sort((a, b) => b.id - a.id)[0];
  const failed = !job && last?.state === "failed" ? last.error : null;

  if (!setup) {
    return null;
  }
  const engine = ai?.components.find((item) => item.id === setup.engine)?.name ?? setup.engine;
  const parts = [engine, setup.media ? "FFmpeg" : "", setup.kitName].filter((part) => part !== "");
  // Where the models of the kit go; the programs lie with PixelIt.
  const folder = kits.find((kit) => kit.id === setup.kit)?.folder ?? "";

  const hint = (
    <>
      <div>{t("studio.video.setupHint")}</div>
      {parts.length > 0 ? <div>{t("studio.video.setupParts", { parts: parts.join(", ") })}</div> : null}
      {folder === "" ? null : <div>{t("ai.kits.folderNext", { path: folder })}</div>}
      {job && job.current !== "" ? <div>{job.current}</div> : null}
      {setup.slow ? <div>{t("studio.video.setupSlow")}</div> : null}
    </>
  );

  return (
    <>
      <Field label="" hint={hint} error={failed ? error(failed) : undefined}>
        {job ? (
          <>
            <LoadState job={job} />
            <Button small onClick={() => void api.jobCancel(job.id).catch(showError)}>
              {t("common.cancel")}
            </Button>
          </>
        ) : (
          <>
            <Button small variant="primary" onClick={() => void api.videoPrepare().catch(showError)}>
              {setup.bytes > 0 ? t("studio.video.setup", { size: formatBytes(setup.bytes) }) : t("studio.video.setupNoSize")}
            </Button>
            <Button small onClick={() => navigate("ai")}>
              {t("studio.video.openKits")}
            </Button>
          </>
        )}
      </Field>
      {job || setup.kit === "" ? null : <KitsHome />}
    </>
  );
}
