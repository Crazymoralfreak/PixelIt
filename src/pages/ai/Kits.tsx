// Kits of models: the files one kind of work needs with what runs them, the
// video engine of PixelIt or ComfyUI templates, installed with one button.

import { useCallback, useEffect, useState } from "react";
import { api } from "../../api";
import { useAppEvent } from "../../api/events";
import { useApp } from "../../app/context";
import { useT } from "../../i18n";
import { formatBytes } from "../../lib/format";
import { isMac } from "../../lib/platform";
import type { AiStatus, JobInfo, Kit } from "../../types";
import { Button, Field, Section, Tag } from "../../ui";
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

/**
 * The folder the model files of kits are downloaded into, with the buttons
 * that choose another one and return to the usual places.
 */
export function KitsHome() {
  const { t } = useT();
  const { ai, refreshAi, showError } = useApp();
  if (!ai) {
    return null;
  }
  const home = ai.settings.apps.kitsHome;
  const keep = async (folder: string) => {
    try {
      await api.aiSettingsSet({ ...ai.settings, apps: { ...ai.settings.apps, kitsHome: folder } });
      refreshAi();
    } catch (error) {
      showError(error);
    }
  };
  const choose = async () => {
    try {
      const folder = await api.pickFolder(home === "" ? undefined : home);
      if (folder) {
        await keep(folder);
      }
    } catch (error) {
      showError(error);
    }
  };
  return (
    <Field label={t("ai.kits.home")} hint={home === "" ? t("ai.kits.homeUsual") : t("ai.kits.homeChosen")}>
      <span className="model-folder-path">{home === "" ? t("ai.kits.homeNone") : home}</span>
      <Button small onClick={() => void choose()}>
        {t("common.browse")}
      </Button>
      {home === "" ? null : (
        <Button small onClick={() => void keep("")}>
          {t("common.reset")}
        </Button>
      )}
    </Field>
  );
}

/** The error of the last install of this kit, when that install failed. */
export function lastFailure(jobs: JobInfo[], kit: Kit): JobInfo["error"] {
  const last = jobs.filter((job) => job.kind === "install" && job.title === kit.name).sort((a, b) => b.id - a.id)[0];
  return last?.state === "failed" ? last.error : null;
}

/** Gigabytes of video memory, as cards are sold: 16 for a card that reports a little less. */
function gigabytes(megabytes: number): number {
  return Math.round(megabytes / 1024);
}

/** `cardMb` is the memory of the largest video card; 0 when none is known. */
function KitCard({ kit, jobs, cardMb }: { kit: Kit; jobs: JobInfo[]; cardMb: number }) {
  const { t, td, error } = useT();
  const { showError } = useApp();
  const job = installJob(jobs, kit.name);
  const failed = job ? null : lastFailure(jobs, kit);
  const open = (url: string) => void api.openUrl(url).catch(showError);
  const small = kit.memoryGb > 0 && cardMb > 0 && gigabytes(cardMb) < kit.memoryGb;
  // A file that is in place shows where the kit lies.
  const here = kit.files.find((file) => file.path !== "")?.path ?? "";

  return (
    <div className="component kit">
      <div className="component-main">
        <div className="component-name">
          {kit.name}
          {kit.ready ? <Tag tone="ok">{t("ai.kits.ready")}</Tag> : null}
          <Tag>{kit.engine ? t("ai.kits.engine") : "ComfyUI"}</Tag>
          {kit.sound ? <Tag>{t("ai.kits.sound")}</Tag> : null}
          {kit.memoryGb > 0 ? <Tag tone={small ? "warning" : "plain"}>{t("ai.kits.memory", { count: kit.memoryGb })}</Tag> : null}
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
        {kit.folder === "" ? (
          <div className="inline-note">{t("ai.kits.noFolder")}</div>
        ) : (
          <div className="component-facts">
            {kit.missingBytes > 0 ? t("ai.kits.folderNext", { path: kit.folder }) : t("ai.kits.folder", { path: kit.folder })}
          </div>
        )}
        {small ? <div className="inline-note">{t("ai.kits.lowMemory", { have: gigabytes(cardMb), need: kit.memoryGb })}</div> : null}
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
            <Button small variant="primary" disabled={kit.folder === ""} onClick={() => api.kitInstall(kit.id).catch(showError)}>
              {kit.missingBytes > 0 ? t("ai.kits.install", { size: formatBytes(kit.missingBytes) }) : t("ai.kits.addTemplates")}
            </Button>
          )}
          {here === "" ? null : (
            <Button small onClick={() => void api.revealPath(here).catch(showError)}>
              {isMac() ? t("common.revealMac") : t("common.reveal")}
            </Button>
          )}
          <Button small onClick={() => open(kit.page)}>
            {t("ai.apps.openPage")}
          </Button>
          {kit.licence === "" ? null : (
            <Button small onClick={() => open(kit.licence)}>
              {kit.terms === "" ? t("ai.kits.licence") : t("ai.kits.licenceNamed", { name: kit.terms })}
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
  const cardMb = Math.max(0, ...ai.hardware.gpus.map((gpu) => gpu.memoryMb));
  return (
    <Section title={t("ai.kits.title")} collapsible defaultOpen>
      <p className="tool-text">{comfy ? t("ai.kits.text") : t("ai.kits.textNoComfy")}</p>
      <KitsHome />
      {kits.some((kit) => kit.gated && !kit.ready) ? <HostKey host={HUGGING_FACE} /> : null}
      {kits.map((kit) => (
        <KitCard key={kit.id} kit={kit} jobs={jobs} cardMb={cardMb} />
      ))}
    </Section>
  );
}
