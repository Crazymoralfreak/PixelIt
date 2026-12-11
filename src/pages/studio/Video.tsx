// The video form: what a clip is made from, where it is made, and the
// fields that source takes for that task. The clip of the request plays
// beside the form.

import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { api } from "../../api";
import { useAppEvent } from "../../api/events";
import { useApp } from "../../app/context";
import { EnglishField } from "../../components/EnglishField";
import { JobRow } from "../../components/JobsPanel";
import { PathField } from "../../components/PathField";
import { useT } from "../../i18n";
import { copyText } from "../../lib/clipboard";
import { isMac } from "../../lib/platform";
import { CLIP_EXTENSIONS, DEFAULT_VIDEO_PROMPT, VIDEO_TASKS, firstSource, isClip, sourcesFor, useVideoOptions } from "../../lib/video";
import type { GeneratedRecord, VideoRequest, VideoSource, VideoTask } from "../../types";
import { Button, EmptyState, Field, NumberInput, Section, Segmented, Select, Tag, TextArea, TextInput } from "../../ui";
import { HostKey } from "../ai/Loads";
import { AutoRun } from "./AutoRun";
import { ClipDialog } from "./ClipDialog";
import { ClipPlayer, type ClipHandle } from "./ClipPlayer";
import { useClipActions } from "./clips";
import type { StudioHandoff } from "./handoff";
import { ServiceStatus } from "./Service";

/** What the form holds. A value a source does not offer gives way to the one it starts with. */
interface Draft {
  task: VideoTask;
  /** The source chosen for each task; a task without one takes the first that is ready. */
  chosen: Partial<Record<VideoTask, VideoSource>>;
  prompts: Record<VideoTask, string>;
  negative: string;
  image: string;
  clip: string;
  duration: number;
  aspect: string;
  resolution: string;
  seed: number | null;
  template: string;
}

const EMPTY: Draft = {
  task: "text",
  chosen: {},
  prompts: { ...DEFAULT_VIDEO_PROMPT },
  negative: "",
  image: "",
  clip: "",
  duration: 0,
  aspect: "",
  resolution: "",
  seed: null,
  template: "",
};

/** The value the form holds when the list has it, then the one the source starts with, then the first. */
function among<T>(list: readonly T[], held: T, own: T, none: T): T {
  if (list.includes(held)) {
    return held;
  }
  if (list.includes(own)) {
    return own;
  }
  return list[0] ?? none;
}

export function Video({ handoff, modes }: { handoff: StudioHandoff | null; modes: ReactNode }) {
  const { t, td } = useT();
  const { ai, jobs, jobResult, navigate, notify, showError, withCloud, confirm, refreshAi } = useApp();
  const { sources, reload } = useVideoOptions();
  const { reveal, saveAs, frameToEditor } = useClipActions();
  const [draft, setDraft] = useState<Draft>(EMPTY);
  const [jobId, setJobId] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const [record, setRecord] = useState<GeneratedRecord | null>(null);
  const [open, setOpen] = useState(false);
  const [seen, setSeen] = useState(0);
  const [launch, setLaunch] = useState(0);
  const player = useRef<ClipHandle>(null);
  const applyPrompt = useRef<(text: string) => Promise<string>>(async (text) => text);
  const applyNegative = useRef<(text: string) => Promise<string>>(async (text) => text);
  const bindPrompt = useCallback((apply: (text: string) => Promise<string>) => {
    applyPrompt.current = apply;
  }, []);
  const bindNegative = useCallback((apply: (text: string) => Promise<string>) => {
    applyNegative.current = apply;
  }, []);

  useEffect(() => {
    if (!handoff || handoff.token === seen) {
      return;
    }
    setSeen(handoff.token);
    switch (handoff.kind) {
      case "video": {
        const made = handoff.record;
        const task: VideoTask = made.task === "image" || made.task === "clip" ? made.task : "text";
        const service = made.service;
        setDraft((current) => ({
          ...current,
          task,
          chosen: service && service !== "trim" ? { ...current.chosen, [task]: service } : current.chosen,
          prompts: { ...current.prompts, [task]: made.prompt },
          negative: made.negative,
          image: task === "image" ? made.source : current.image,
          clip: task === "clip" ? made.source : current.clip,
          duration: made.duration ?? 0,
          aspect: made.aspect ?? "",
          resolution: made.resolution ?? "",
          seed: null,
          template: made.template ?? "",
        }));
        if (handoff.run) {
          setLaunch(handoff.token);
        }
        break;
      }
      case "clip":
        setDraft((current) => ({ ...current, task: "clip", clip: handoff.path }));
        break;
      case "repeat":
      case "seed":
      case "edit":
      case "similar":
      case "variants":
      case "drop":
        // A request for a picture: the picture form takes it.
        break;
      default: {
        const unreachable: never = handoff;
        throw new Error(`Unknown handoff: ${String(unreachable)}`);
      }
    }
  }, [handoff, seen]);

  // A clip deleted in the history is no longer the result shown here.
  useAppEvent("generated:changed", () => {
    if (!record) {
      return;
    }
    const file = record.pictures[0]?.file;
    void api
      .generatedList()
      .then((records) => {
        if (!records.some((item) => item.pictures.some((picture) => picture.file === file))) {
          setRecord(null);
          setOpen(false);
        }
      })
      .catch(() => undefined);
  });

  const set = (patch: Partial<Draft>) => setDraft((current) => ({ ...current, ...patch }));

  const task = draft.task;
  const having = sourcesFor(sources, task);
  const asked = draft.chosen[task];
  const source: VideoSource | "" = having.some((item) => item.source === asked) && asked ? asked : firstSource(sources, task);
  const place = having.find((item) => item.source === source);
  const choice = place?.tasks.find((item) => item.task === task);
  const template = choice?.templates.find((item) => item.id === draft.template) ?? choice?.templates[0];
  const ownDuration = template?.duration || choice?.duration || 0;
  const durations = choice
    ? [...new Set([...choice.durations, ...(choice.durations.length > 0 && ownDuration > 0 ? [ownDuration] : [])])].sort((a, b) => a - b)
    : [];
  const duration = among(durations, draft.duration, ownDuration, 0);
  const aspects = choice?.aspects ?? [];
  const aspect = among(aspects, draft.aspect, template?.aspect || choice?.aspect || "", "");
  const resolutions = choice?.resolutions ?? [];
  const resolution = among(resolutions, draft.resolution, choice?.resolution ?? "", "");
  const takesNegative = template ? template.negative : (choice?.negative ?? false);
  const takesSeed = choice?.seed ?? false;
  const prompt = draft.prompts[task];
  const input = task === "image" ? draft.image : task === "clip" ? draft.clip : "";
  const ready = choice !== undefined && choice.missing === "";
  const job = jobId === null ? undefined : jobs.find((item) => item.id === jobId);
  const made = record?.pictures[0];

  const run = async () => {
    if (!choice || source === "" || !ready) {
      return;
    }
    const written = await applyPrompt.current(prompt);
    if (written.trim() === "") {
      return;
    }
    const negative = takesNegative ? await applyNegative.current(draft.negative) : "";
    const request: VideoRequest = {
      task,
      source,
      prompt: written,
      negative,
      image: task === "image" ? draft.image : "",
      clip: task === "clip" ? draft.clip : "",
      duration,
      aspect,
      resolution,
      seed: takesSeed ? draft.seed : null,
      template: source === "comfy" ? (template?.id ?? "") : "",
    };
    setBusy(true);
    setRecord(null);
    try {
      const id = await withCloud((confirmed) => api.videoStart(request, confirmed));
      setJobId(id);
      setRecord(await jobResult<GeneratedRecord>(id));
    } catch (error) {
      showError(error);
    } finally {
      setBusy(false);
      setJobId(null);
    }
  };

  /** Switches the outside services on, with the consent the AI page asks for. */
  const allowCloud = async (host: string) => {
    if (!ai) {
      return;
    }
    const agreed = await confirm({
      title: t("ai.allowCloudTitle"),
      text: t("ai.allowCloudText", { host }),
      confirmLabel: t("ai.allowCloudYes"),
    });
    if (!agreed) {
      return;
    }
    try {
      await api.aiSettingsSet({ ...ai.settings, allowCloud: true });
      refreshAi();
      reload();
    } catch (error) {
      showError(error);
    }
  };

  /** What the chosen source still needs before it can make a clip. */
  const missing = () => {
    if (!choice || !place) {
      return null;
    }
    switch (choice.missing) {
      case "":
        return null;
      case "kit":
        return (
          <Field label="" hint={t("studio.video.needKit")}>
            <Button small variant="primary" onClick={() => navigate("ai")}>
              {t("studio.video.openKits")}
            </Button>
          </Field>
        );
      case "cloudOff":
        return (
          <Field label="" hint={t("studio.video.needCloud", { name: place.name })}>
            <Button small variant="primary" onClick={() => void allowCloud(place.host)}>
              {t("ai.allowCloudYes")}
            </Button>
          </Field>
        );
      case "key":
        return <HostKey host={place.host} onChange={reload} />;
      default: {
        const unreachable: never = choice.missing;
        return unreachable;
      }
    }
  };

  const form = () => {
    if (!choice || !place) {
      return (
        <Field label="" hint={t("studio.video.noSource")}>
          <Button small variant="primary" onClick={() => navigate("ai")}>
            {t("studio.setUp")}
          </Button>
        </Field>
      );
    }
    return (
      <>
        <Field label={t("studio.video.source")}>
          <Segmented
            value={place.source}
            options={having.map((item) => ({ value: item.source, label: item.name }))}
            onChange={(next) => set({ chosen: { ...draft.chosen, [task]: next } })}
          />
        </Field>
        {missing()}
        {place.source === "comfy" && choice.templates.length > 1 ? (
          <Field label={t("studio.video.template")}>
            <Select
              value={template?.id ?? ""}
              options={choice.templates.map((item) => ({ value: item.id, label: item.name }))}
              onChange={(id) => set({ template: id, duration: 0, aspect: "" })}
            />
          </Field>
        ) : null}
        {task === "image" ? (
          <Field label={t("studio.video.image")} hint={t("studio.video.imageHint")}>
            <PathField kind="picture" value={draft.image} onChange={(image) => set({ image })} />
          </Field>
        ) : null}
        {task === "clip" ? (
          <Field
            label={t("studio.video.clip")}
            hint={choice.longest > 0 ? t("studio.video.clipLongest", { count: choice.longest }) : t("studio.video.clipHint")}
          >
            <PathField
              kind="file"
              filter={{ name: t("studio.video.clipFiles"), extensions: CLIP_EXTENSIONS }}
              value={draft.clip}
              onChange={(clip) => set({ clip })}
            />
          </Field>
        ) : null}
        <Field label={task === "clip" ? t("studio.video.changePrompt") : t("studio.prompt")}>
          <EnglishField value={prompt} onChange={(text) => set({ prompts: { ...draft.prompts, [task]: text } })} bind={bindPrompt}>
            {({ onBlur }) => (
              <TextArea
                value={prompt}
                onChange={(text) => set({ prompts: { ...draft.prompts, [task]: text } })}
                onBlur={onBlur}
                rows={4}
                placeholder={DEFAULT_VIDEO_PROMPT[task]}
              />
            )}
          </EnglishField>
        </Field>
        {takesNegative ? (
          <Field label={t("studio.negative")}>
            <EnglishField value={draft.negative} onChange={(negative) => set({ negative })} bind={bindNegative}>
              {({ onBlur }) => <TextInput value={draft.negative} onChange={(negative) => set({ negative })} onBlur={onBlur} wide />}
            </EnglishField>
          </Field>
        ) : null}
        {durations.length > 0 ? (
          <Field label={t("studio.video.duration")}>
            <Segmented
              value={String(duration)}
              options={durations.map((seconds) => ({ value: String(seconds), label: t("studio.video.seconds", { count: seconds }) }))}
              onChange={(seconds) => set({ duration: Number(seconds) })}
            />
          </Field>
        ) : null}
        {aspects.length > 0 ? (
          <Field label={t("studio.aspect")}>
            {aspects.map((item) => (
              <Button key={item} small variant={item === aspect ? "primary" : "default"} onClick={() => set({ aspect: item })}>
                {item}
              </Button>
            ))}
          </Field>
        ) : task === "text" ? null : (
          <p className="tool-text">{task === "image" ? t("studio.video.shapeOfImage") : t("studio.video.shapeOfClip")}</p>
        )}
        {resolutions.length > 0 ? (
          <Field label={t("studio.video.resolution")}>
            <Segmented
              value={resolution}
              options={resolutions.map((item) => ({ value: item, label: item }))}
              onChange={(next) => set({ resolution: next })}
            />
          </Field>
        ) : null}
        {takesSeed ? (
          <Field label={t("studio.seed")}>
            <Button small variant={draft.seed === null ? "primary" : "default"} onClick={() => set({ seed: null })}>
              {t("studio.seedRandom")}
            </Button>
            <Button
              small
              variant={draft.seed === null ? "default" : "primary"}
              onClick={() => set({ seed: draft.seed ?? Math.floor(Math.random() * 0xffffffff) })}
            >
              {t("studio.seedPin")}
            </Button>
            {draft.seed === null ? null : (
              <NumberInput value={draft.seed} onChange={(seed) => set({ seed })} min={0} max={4294967295} wide />
            )}
          </Field>
        ) : null}
        <div className="tool-run">
          <Tag tone={place.remote ? "warning" : "ok"}>
            {place.name} · {place.remote ? t("ai.remote") : t("ai.local")}
          </Tag>
          <Button
            variant="primary"
            disabled={busy || !ready || prompt.trim() === "" || (task !== "text" && input.trim() === "")}
            onClick={() => void run()}
          >
            {busy ? t("common.working") : t("studio.video.run")}
          </Button>
        </div>
        {job ? <JobRow job={job} /> : null}
        {place.source === "comfy" ? <p className="tool-text">{t("studio.video.slow")}</p> : null}
      </>
    );
  };

  return (
    <div className="columns">
      <div className="column">
        <Section>
          <div className="studio-form-head">
            {modes}
            {source === "comfy" ? <ServiceStatus provider="comfy" onReady={reload} /> : null}
          </div>
          <Field label={t("studio.video.taskLabel")}>
            <Segmented
              value={task}
              options={VIDEO_TASKS.map((value) => ({ value, label: td(`studio.video.task.${value}`) }))}
              onChange={(next) => set({ task: next })}
            />
          </Field>
          {form()}
        </Section>
      </div>
      <div className="column">
        {record && made ? (
          <div className="gallery-item">
            {isClip(made.file) ? (
              <ClipPlayer key={made.file} ref={player} file={made.file} />
            ) : (
              // A template that saves an animated picture: the web view plays it as a picture.
              <p className="tool-text">{t("studio.video.animated")}</p>
            )}
            <div className="gallery-actions">
              {isClip(made.file) ? (
                <Button small onClick={() => setOpen(true)}>
                  {t("studio.open")}
                </Button>
              ) : null}
              <Button small disabled={busy} onClick={() => void run()}>
                {t("studio.more")}
              </Button>
              {isClip(made.file) ? (
                <>
                  <Button small onClick={() => set({ task: "clip", clip: made.file })}>
                    {t("studio.editThis")}
                  </Button>
                  <Button small onClick={() => void frameToEditor(made.file, player.current)}>
                    {t("studio.video.frame")}
                  </Button>
                </>
              ) : null}
              <Button small onClick={() => reveal(made.file)}>
                {isMac() ? t("common.revealMac") : t("common.reveal")}
              </Button>
              <Button small onClick={() => void saveAs(made.file)}>
                {t("studio.video.saveAs")}
              </Button>
              <Button
                small
                onClick={() => {
                  void confirm({ title: t("studio.delete"), text: t("studio.deleteText", { count: 1 }), danger: true }).then((agreed) => {
                    if (agreed) {
                      void api.generatedDelete([made.file]).then(() => setRecord(null)).catch(showError);
                    }
                  });
                }}
              >
                {t("studio.delete")}
              </Button>
            </div>
          </div>
        ) : busy ? (
          <div className="studio-pending studio-pending-wide">{t("studio.video.pending")}</div>
        ) : (
          <EmptyState title={t("studio.video.emptyTitle")} text={t("studio.video.emptyText")} />
        )}
      </div>
      {open && record && made ? (
        <ClipDialog
          items={[{ record, picture: made }]}
          index={0}
          onIndex={() => undefined}
          onClose={() => setOpen(false)}
          onRepeat={() => setOpen(false)}
          onVariants={() => {
            setOpen(false);
            void run();
          }}
          onEdit={(file) => {
            setOpen(false);
            set({ task: "clip", clip: file });
          }}
          onCopy={(text) => void copyText(text).then((copied) => copied && notify(t("common.copied")))}
          onDelete={(files) => {
            void api
              .generatedDelete(files)
              .then(() => {
                setRecord(null);
                setOpen(false);
              })
              .catch(showError);
          }}
          onFavorite={(file, on) => {
            void api
              .generatedFavorite(file, on)
              .then(() => setRecord({ ...record, pictures: record.pictures.map((picture) => ({ ...picture, favorite: on })) }))
              .catch(showError);
          }}
          onTrimmed={(part) => setRecord(part)}
        />
      ) : null}
      <AutoRun token={launch} onRun={() => void run()} />
    </div>
  );
}
