// Kits of models: the files one kind of work needs and the ComfyUI templates
// that run them, installed with one button.

import { useCallback, useEffect, useState } from "react";
import { api } from "../../api";
import { useAppEvent } from "../../api/events";
import { useApp } from "../../app/context";
import { useT } from "../../i18n";
import { formatBytes } from "../../lib/format";
import type { AiStatus, JobInfo, Kit } from "../../types";
import { Button, Section, Tag } from "../../ui";
import { HUGGING_FACE, HostKey, LoadState, installJob } from "./Loads";

/** The kits, read again when a download ends or the model folders change. */
export function useKits(): Kit[] {
  const [kits, setKits] = useState<Kit[]>([]);
  const reload = useCallback(() => {
    api
      .kitsList()
      .then(setKits)
      .catch(() => setKits([]));
  }, []);
  useEffect(reload, [reload]);
  useAppEvent("ai:changed", reload);
  useAppEvent("templates:changed", reload);
  return kits;
}

/** The error of the last install of this kit, when that install failed. */
function lastFailure(jobs: JobInfo[], kit: Kit): JobInfo["error"] {
  const last = jobs.filter((job) => job.kind === "install" && job.title === kit.name).sort((a, b) => b.id - a.id)[0];
  return last?.state === "failed" ? last.error : null;
}

function KitCard({ kit, jobs }: { kit: Kit; jobs: JobInfo[] }) {
  const { t, td, error } = useT();
  const { showError } = useApp();
  const job = installJob(jobs, kit.name);
  const failed = job ? null : lastFailure(jobs, kit);
  const open = (url: string) => void api.openUrl(url).catch(showError);

  return (
    <div className="component kit">
      <div className="component-main">
        <div className="component-name">
          {kit.name}
          {kit.ready ? <Tag tone="ok">{t("ai.kits.ready")}</Tag> : null}
        </div>
        <div className="component-facts">{td(`ai.kits.about.${kit.id}`, undefined, "")}</div>
        <ul className="kit-files">
          {kit.files.map((file) => (
            <li key={file.name} className={file.path === "" ? "kit-file" : "kit-file kit-file-here"} title={file.path}>
              <span className="kit-file-name">{file.name}</span>
              <span>{td(`ai.apps.kind.${file.kind}`)}</span>
              <span>{file.path === "" ? formatBytes(file.bytes) : t("ai.apps.downloaded")}</span>
            </li>
          ))}
        </ul>
        {kit.outdated ? <div className="inline-note">{t("ai.kits.outdated", { version: kit.needs })}</div> : null}
        {kit.gated && !kit.ready ? <div className="component-facts">{t("ai.kits.gated")}</div> : null}
        {job ? (
          <>
            <LoadState job={job} />
            <div className="component-facts">{job.current}</div>
          </>
        ) : null}
        {failed ? (
          <div className="component-facts kit-failed" role="alert">
            {error(failed)}
          </div>
        ) : null}
        <div className="kit-actions">
          {job ? (
            <Button small onClick={() => api.jobCancel(job.id).catch(showError)}>
              {t("common.cancel")}
            </Button>
          ) : kit.ready ? null : (
            <Button small variant="primary" onClick={() => api.kitInstall(kit.id).catch(showError)}>
              {kit.missingBytes > 0 ? t("ai.kits.install", { size: formatBytes(kit.missingBytes) }) : t("ai.kits.addTemplates")}
            </Button>
          )}
          <Button small onClick={() => open(kit.page)}>
            {t("ai.apps.openPage")}
          </Button>
          {kit.licence === "" ? null : (
            <Button small onClick={() => open(kit.licence)}>
              {t("ai.kits.licence")}
            </Button>
          )}
        </div>
      </div>
    </div>
  );
}

export function KitsSection({ ai }: { ai: AiStatus }) {
  const { t } = useT();
  const { jobs } = useApp();
  const kits = useKits();
  if (kits.length === 0) {
    return null;
  }
  const comfy = (ai.settings.apps?.comfy.home ?? "") !== "";
  return (
    <Section title={t("ai.kits.title")} collapsible defaultOpen>
      <p className="tool-text">{comfy ? t("ai.kits.text") : t("ai.kits.textNoComfy")}</p>
      {kits.some((kit) => kit.gated && !kit.ready) ? <HostKey host={HUGGING_FACE} /> : null}
      {kits.map((kit) => (
        <KitCard key={kit.id} kit={kit} jobs={jobs} />
      ))}
    </Section>
  );
}
