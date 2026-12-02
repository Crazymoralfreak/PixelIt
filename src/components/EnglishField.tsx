// The "into English" control under a prompt field. Leaving the field, or
// starting a generation, replaces the text with the translation.

import { useEffect, useRef, useState, type ReactNode } from "react";
import { api } from "../api";
import { useApp } from "../app/context";
import { useT } from "../i18n";
import type { AiSettings } from "../types";
import { Button, Checkbox, Select } from "../ui";

const MODEL = "m2m100-418m";

/** Latin letters only: the text already looks English, so it is not sent again. */
export function plainEnglish(text: string): boolean {
  let letter = false;
  for (const char of text.trim()) {
    if (char.charCodeAt(0) > 127) {
      return false;
    }
    if ((char >= "A" && char <= "Z") || (char >= "a" && char <= "z")) {
      letter = true;
    }
  }
  return letter;
}

export function EnglishField({
  value,
  onChange,
  bind,
  children,
}: {
  value: string;
  onChange: (value: string) => void;
  /** Receives the function a generation calls before it starts. */
  bind?: (apply: (text: string) => Promise<string>) => void;
  children: (events: { onBlur: () => void }) => ReactNode;
}) {
  const { t } = useT();
  const { ai, jobs, refreshAi, showError, withCloud } = useApp();
  const [starting, setStarting] = useState(false);
  const listed = jobs.some(
    (job) =>
      job.kind === "install" &&
      job.title === MODEL &&
      (job.state === "queued" || job.state === "running" || job.state === "paused"),
  );
  const downloading = starting || listed;
  const settings = ai?.settings;
  const enabled = settings?.translatePrompts ?? false;
  const source = settings?.translateWith === "assistant" ? "assistant" : "local";
  const installed = ai?.components.some((item) => item.id === MODEL && item.installed) ?? false;
  useEffect(() => {
    if (listed) {
      setStarting(false);
    }
  }, [listed]);

  const seen = useRef(new Set<string>());
  const [undo, setUndo] = useState<string | null>(null);
  const onChangeRef = useRef(onChange);
  onChangeRef.current = onChange;

  const apply = async (text: string): Promise<string> => {
    const trimmed = text.trim();
    if (!enabled || trimmed === "" || plainEnglish(trimmed) || seen.current.has(trimmed)) {
      return text;
    }
    if (source === "local" && !installed) {
      return text;
    }
    try {
      const english =
        source === "assistant"
          ? await withCloud((confirmed) => api.promptTranslate(trimmed, "assistant", confirmed))
          : await api.promptTranslate(trimmed, "local", false);
      const next = english.trim();
      seen.current.add(trimmed);
      if (next === "" || next === text) {
        return text;
      }
      seen.current.add(next);
      setUndo(text);
      onChangeRef.current(next);
      return next;
    } catch (error) {
      showError(error);
      return text;
    }
  };

  const applyRef = useRef(apply);
  applyRef.current = apply;
  useEffect(() => {
    bind?.((text) => applyRef.current(text));
  }, [bind]);

  const save = (patch: Partial<AiSettings>) => {
    if (!settings) {
      return;
    }
    void api
      .aiSettingsSet({ ...settings, ...patch })
      .then(() => refreshAi())
      .catch(showError);
  };

  return (
    <>
      {children({
        onBlur: () => {
          void apply(value);
        },
      })}
      <div className="english-row">
        <Checkbox checked={enabled} label={t("english.label")} onChange={(translatePrompts) => save({ translatePrompts })} />
        <Select
          value={source}
          disabled={!enabled}
          options={[
            { value: "local", label: t("english.local") },
            { value: "assistant", label: t("english.assistant") },
          ]}
          onChange={(translateWith) => save({ translateWith })}
        />
        {enabled && source === "local" && !installed ? (
          <Button
            small
            disabled={downloading}
            onClick={() => {
              if (downloading) {
                return;
              }
              setStarting(true);
              void api.componentInstall(MODEL).catch((error: unknown) => {
                setStarting(false);
                showError(error);
              });
            }}
          >
            {downloading ? t("jobs.state.running") : t("english.download")}
          </Button>
        ) : null}
        {undo !== null ? (
          <Button
            small
            onClick={() => {
              onChange(undo);
              setUndo(null);
            }}
          >
            {t("english.undo")}
          </Button>
        ) : null}
      </div>
    </>
  );
}
