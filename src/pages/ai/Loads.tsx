// What the sections of models share: a download in progress and the key of
// a site that asks for one.

import { useEffect, useState } from "react";
import { api } from "../../api";
import { useApp } from "../../app/context";
import { jobAmount } from "../../components/JobsPanel";
import { useT } from "../../i18n";
import { formatDuration } from "../../lib/format";
import { isMac } from "../../lib/platform";
import type { JobInfo } from "../../types";
import { Button, Field, Progress, Tag, TextInput } from "../../ui";

/** The host whose key opens a Hugging Face repository that asks for consent. */
export const HUGGING_FACE = "huggingface.co";

/** The download with this title that is waiting or on its way. */
export function installJob(jobs: JobInfo[], title: string) {
  return jobs.find(
    (item) =>
      item.kind === "install" &&
      item.title === title &&
      (item.state === "queued" || item.state === "running" || item.state === "paused"),
  );
}

/** A download as a card or a row can hold it: the bar, the share, the amount and the time left. */
export function LoadState({ job }: { job: JobInfo }) {
  const { t, td } = useT();
  const share = job.total > 0 ? `${Math.min(100, Math.floor((job.done / job.total) * 100))}%` : td(`jobs.state.${job.state}`);
  const amount = jobAmount(job);
  return (
    <div className="model-load">
      <Progress done={job.done} total={job.state === "queued" ? 1 : job.total} />
      <div className="model-load-text">
        <span>{share}</span>
        {amount ? <span>{amount}</span> : null}
      </div>
      {job.etaSeconds !== null && job.state === "running" ? (
        <div className="model-load-text">{t("jobs.eta", { time: formatDuration(job.etaSeconds) })}</div>
      ) : null}
    </div>
  );
}

/** The key of a site that keeps models, stored for that host and sent with a download from it. */
export function HostKey({
  host,
  onChange,
}: {
  host: string;
  /** The key was stored or removed. */
  onChange?: (stored: boolean) => void;
}) {
  const { t } = useT();
  const { notify, showError } = useApp();
  const [stored, setStored] = useState(false);
  const [typed, setTyped] = useState("");

  useEffect(() => {
    let alive = true;
    api
      .aiKeyHas(host)
      .then((has) => alive && setStored(has))
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, [host]);

  const save = (text: string) => {
    const key = text.trim();
    if (key === "") {
      return;
    }
    api
      .aiKeySet(host, key)
      .then(() => {
        setStored(true);
        setTyped("");
        notify(t("ai.keySaved"));
        onChange?.(true);
      })
      .catch(showError);
  };

  return (
    <Field label={t("ai.key")} hint={isMac() ? t("ai.keyHintMac", { host }) : t("ai.keyHint", { host })}>
      {stored ? (
        <>
          <Tag tone="ok">{t("ai.keyStored")}</Tag>
          <Button
            small
            onClick={() => {
              api
                .aiKeyDelete(host)
                .then(() => {
                  setStored(false);
                  onChange?.(false);
                })
                .catch(showError);
            }}
          >
            {t("common.delete")}
          </Button>
        </>
      ) : (
        <TextInput
          value={typed}
          onChange={setTyped}
          type="password"
          autoComplete="off"
          placeholder={t("ai.keyPaste")}
          onBlur={() => save(typed)}
          onKeyDown={(event) => {
            if (event.key === "Enter") {
              save(typed);
            }
          }}
          wide
        />
      )}
    </Field>
  );
}
