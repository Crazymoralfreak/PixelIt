// A kit installed from the form that needs it: one button downloads the
// models and adds the templates, and the form takes them once they are in.

import { api } from "../../api";
import { useApp } from "../../app/context";
import { useT } from "../../i18n";
import { formatBytes } from "../../lib/format";
import { Button, Field } from "../../ui";
import { KitsHome, lastFailure, useKits } from "../ai/Kits";
import { LoadState, installJob } from "../ai/Loads";

export function KitSetup({ id }: { id: string }) {
  const { t, error } = useT();
  const { jobs, navigate, showError } = useApp();
  const kit = useKits().find((item) => item.id === id);
  const kits = (
    <Button small onClick={() => navigate("ai")}>
      {t("studio.video.openKits")}
    </Button>
  );

  if (!kit) {
    return (
      <Field label="" hint={t("studio.video.needKit")}>
        {kits}
      </Field>
    );
  }
  const job = installJob(jobs, kit.name);
  const failed = job ? null : lastFailure(jobs, kit);
  const hint = (
    <>
      <div>{t("studio.video.needKit")}</div>
      {job && job.current !== "" ? <div>{job.current}</div> : null}
      {kit.folder === "" ? <div>{t("ai.kits.noFolder")}</div> : <div>{t("ai.kits.folderNext", { path: kit.folder })}</div>}
      {kit.outdated ? <div>{t("ai.kits.outdated", { version: kit.needs })}</div> : null}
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
            <Button small variant="primary" disabled={kit.folder === ""} onClick={() => void api.kitInstall(kit.id).catch(showError)}>
              {kit.missingBytes > 0
                ? t("studio.video.kitSetup", { name: kit.name, size: formatBytes(kit.missingBytes) })
                : t("ai.kits.addTemplates")}
            </Button>
            {kits}
          </>
        )}
      </Field>
      {job ? null : <KitsHome />}
    </>
  );
}
