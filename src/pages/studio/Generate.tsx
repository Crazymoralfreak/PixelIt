// The generation forms behind one switch: a new picture, a change of one
// that is already here, or a clip. The picture form holds the generator,
// the prompt and the styles; the video form is in `Video.tsx`.

import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { api } from "../../api";
import { useAppEvent } from "../../api/events";
import { useApp } from "../../app/context";
import { EnglishField } from "../../components/EnglishField";
import { GeneratorPicker } from "../../components/GeneratorPicker";
import { JobRow } from "../../components/JobsPanel";
import { PathField } from "../../components/PathField";
import { ReferencesField } from "../../components/ReferencesField";
import { TemplatePicker } from "../../components/TemplatePicker";
import { TuningFields } from "../../components/TuningFields";
import { useT } from "../../i18n";
import { copyText } from "../../lib/clipboard";
import { NO_TUNING, defaultsKey, isOutside, modelOf, shownRequest, tuningEmpty, tuningOf } from "../../lib/generation";
import { BUILTIN_TEMPLATE, takesReferences, templateOf, useTemplates } from "../../lib/templates";
import type {
  ComfyTemplate,
  Expand,
  GeneratePreview,
  GenerateRequest,
  GeneratedRecord,
  Generation,
  GenerationProvider,
  Stroke,
} from "../../types";
import { Button, EmptyState, Field, Section, Segmented, Slider, Tag, TextArea } from "../../ui";
import { Advanced } from "./Advanced";
import { AutoRun } from "./AutoRun";
import { EditSource } from "./EditSource";
import { ASPECTS, NO_EXPAND, applyStyles, expandEmpty, fitRatio, withModel } from "./format";
import { GeneratorSetup, useGeneratorLack } from "./GeneratorSetup";
import type { StudioHandoff } from "./handoff";
import { PictureDialog } from "./PictureDialog";
import { RecentTray, stepped, useRecent, useTraySwitch, withResult } from "./Recent";
import { Results } from "./Results";
import { ServiceStatus } from "./Service";
import { StyleBar, useStyles } from "./Styles";
import { UpscaleFields, tellUpscale } from "./UpscaleOptions";
import { useUpscale } from "./upscale";
import { Video } from "./Video";

/** What the form makes: a new picture, a change of a picture, or a clip. */
type StudioMode = "create" | "edit" | "video";
type PictureMode = Exclude<StudioMode, "video">;

/** Scale applied to every picture right after it is generated. 0 leaves it, 1 keeps the size and runs the upscaler. */
type Enlarge = 0 | 1 | 2 | 4;
const ENLARGE: readonly Enlarge[] = [0, 1, 2, 4];

const CLOUD_SIZES: ReadonlyArray<readonly [number, number, number, number]> = [
  [1, 1, 1024, 1024],
  [3, 2, 1536, 1024],
  [2, 3, 1024, 1536],
  [16, 9, 1792, 1024],
  [9, 16, 1024, 1792],
];

export function Generate({ handoff }: { handoff: StudioHandoff | null }) {
  const { t } = useT();
  const [mode, setMode] = useState<StudioMode>("create");
  // The picture form keeps its mode while the video form is shown.
  const [picture, setPicture] = useState<PictureMode>("create");
  const seen = useRef(0);

  const change = useCallback((next: StudioMode) => {
    setMode(next);
    if (next !== "video") {
      setPicture(next);
    }
  }, []);

  useEffect(() => {
    if (!handoff || handoff.token === seen.current) {
      return;
    }
    seen.current = handoff.token;
    switch (handoff.kind) {
      case "video":
      case "clip":
      case "continue":
      case "storyboard":
        setMode("video");
        break;
      case "seed":
        // A seed is for a picture: the form that takes it comes back.
        setMode((current) => (current === "video" ? picture : current));
        break;
      case "repeat":
      case "edit":
      case "similar":
      case "variants":
      case "drop":
        // The picture form chooses its own mode for these.
        break;
      default: {
        const unreachable: never = handoff;
        throw new Error(`Unknown handoff: ${String(unreachable)}`);
      }
    }
  }, [handoff, picture]);

  const modes = (
    <Segmented
      value={mode}
      options={[
        { value: "create", label: t("studio.modeCreate") },
        { value: "edit", label: t("studio.modeEdit") },
        { value: "video", label: t("studio.modeVideo") },
      ]}
      onChange={change}
    />
  );

  return (
    <>
      <div hidden={mode === "video"}>
        <Pictures handoff={handoff} mode={picture} onMode={change} modes={modes} />
      </div>
      <div hidden={mode !== "video"}>
        <Video handoff={handoff} modes={modes} />
      </div>
    </>
  );
}

function Pictures({
  handoff,
  mode,
  onMode,
  modes,
}: {
  handoff: StudioHandoff | null;
  mode: PictureMode;
  onMode: (mode: PictureMode) => void;
  /** The switch between the forms, shown at the head of this one. */
  modes: ReactNode;
}) {
  const { t, td } = useT();
  const { ai, jobs, jobResult, openInEditor, addToQueue, notify, showError, withCloud, refreshAi } = useApp();
  const { styles, reload } = useStyles();
  const templates = useTemplates();
  const { ensure: ensureUpscale, upscale, refine } = useUpscale();
  const [enlarge, setEnlarge] = useState<Enlarge>(0);
  // Counts the starts of the generator, so the lists of models are asked for again.
  const [started, setStarted] = useState(0);
  const [refining, setRefining] = useState(false);
  const generation = ai?.settings.generation;
  const setMode = onMode;
  const [request, setRequest] = useState<GenerateRequest | null>(null);
  const [source, setSource] = useState("");
  const [strokes, setStrokes] = useState<Stroke[]>([]);
  const [expand, setExpand] = useState<Expand>(NO_EXPAND);
  const [previousPrompt, setPreviousPrompt] = useState<string | null>(null);
  const [showFinal, setShowFinal] = useState(false);
  const [jobId, setJobId] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const [previews, setPreviews] = useState<GeneratePreview[]>([]);
  // The result of the last request, and the picture of the tray that is shown in its place.
  const [record, setRecord] = useState<GeneratedRecord | null>(null);
  const [chosen, setChosen] = useState<string | null>(null);
  const recent = useRecent("picture");
  const root = useRef<HTMLDivElement>(null);
  // The picture the dialog shows.
  const [open, setOpen] = useState<string | null>(null);
  const [seen, setSeen] = useState(0);
  const [launch, setLaunch] = useState<{ token: number; patch: Partial<GenerateRequest>; source: string | null } | null>(null);
  const applyPrompt = useRef<(text: string) => Promise<string>>(async (text) => text);
  const applyNegative = useRef<(text: string) => Promise<string>>(async (text) => text);
  const bindPrompt = useCallback((apply: (text: string) => Promise<string>) => {
    applyPrompt.current = apply;
  }, []);
  const bindNegative = useCallback((apply: (text: string) => Promise<string>) => {
    applyNegative.current = apply;
  }, []);

  useEffect(() => {
    if (!generation || request) {
      return;
    }
    setRequest({
      prompt: "",
      negative: generation.negative,
      width: generation.width,
      height: generation.height,
      steps: generation.steps,
      cfg: generation.cfg,
      seed: null,
      count: 1,
      strength: 0.6,
      provider: generation.provider,
      model: modelOf(generation),
      styles: generation.styles,
      tuning: tuningOf(generation, generation.provider, modelOf(generation)) ?? NO_TUNING,
      template: "",
      references: [],
    });
  }, [generation, request]);

  // A generator chosen on the page of models reaches the form. One the form
  // chose itself is in the request before the settings tell it back.
  const settled = generation?.provider;
  const known = useRef(settled);
  useEffect(() => {
    if (!generation || known.current === generation.provider) {
      return;
    }
    const first = known.current === undefined;
    known.current = generation.provider;
    if (first) {
      return;
    }
    setRequest((current) => {
      if (!current || current.provider === generation.provider) {
        return current;
      }
      const model = modelOf(generation);
      return {
        ...current,
        provider: generation.provider,
        model,
        width: generation.width,
        height: generation.height,
        steps: generation.steps,
        cfg: generation.cfg,
        tuning: tuningOf(generation, generation.provider, model) ?? NO_TUNING,
        template: "",
      };
    });
  }, [generation]);

  // A template is for one kind of request: the other kind goes back to the one of the settings.
  useEffect(() => {
    setRequest((current) => {
      if (!current || current.template === "") {
        return current;
      }
      const asked = templates.find((item) => item.id === current.template);
      return asked && asked.task !== mode ? { ...current, template: "" } : current;
    });
  }, [mode, templates]);

  useEffect(() => {
    if (!handoff || handoff.token === seen || !request) {
      return;
    }
    setSeen(handoff.token);
    switch (handoff.kind) {
      case "repeat": {
        const target = handoff.record.provider === "none" ? request.provider : handoff.record.provider;
        // A picture made without any keeps what the form has now, as long as
        // the generator is the same: the names belong to the generator.
        const tuning = !tuningEmpty(handoff.record.tuning)
          ? handoff.record.tuning
          : target === request.provider
            ? request.tuning
            : NO_TUNING;
        setMode("create");
        setRequest({
          ...request,
          prompt: handoff.record.prompt,
          negative: handoff.record.negative,
          width: handoff.record.width || request.width,
          height: handoff.record.height || request.height,
          steps: handoff.record.steps || request.steps,
          cfg: handoff.record.cfg || request.cfg,
          seed: null,
          styles: handoff.record.styles,
          provider: target,
          model: handoff.record.model,
          tuning,
          template: handoff.record.template ?? "",
          references: handoff.record.references ?? [],
        });
        break;
      }
      case "seed":
        setRequest({ ...request, seed: handoff.seed });
        break;
      case "edit":
        setMode("edit");
        setSource(handoff.path);
        setStrokes([]);
        setExpand(NO_EXPAND);
        // A picture of the history that is opened to be changed stands in the tray.
        recent.add(handoff.path);
        setChosen(handoff.path);
        break;
      case "similar":
        setMode("edit");
        setSource(handoff.path);
        setStrokes([]);
        setExpand(NO_EXPAND);
        setRequest({ ...request, prompt: handoff.record.prompt, strength: 0.35, seed: null, count: 1 });
        setLaunch({
          token: handoff.token,
          patch: { prompt: handoff.record.prompt, strength: 0.35, seed: null, count: 1 },
          source: handoff.path,
        });
        break;
      case "variants":
        setMode("create");
        setRequest({
          ...request,
          prompt: handoff.record.prompt,
          negative: handoff.record.negative,
          seed: null,
          count: 1,
          styles: handoff.record.styles,
        });
        setLaunch({
          token: handoff.token,
          patch: { prompt: handoff.record.prompt, negative: handoff.record.negative, seed: null, count: 1, styles: handoff.record.styles },
          source: null,
        });
        break;
      case "video":
      case "clip":
      case "continue":
      case "storyboard":
        // A request for a clip: the video form takes it.
        break;
      case "drop":
        setMode("create");
        void api
          .pictureParameters(handoff.path)
          .then((parameters) => {
            if (!parameters) {
              setMode("edit");
              setSource(handoff.path);
              return;
            }
            setRequest((current) =>
              current
                ? {
                    ...current,
                    prompt: parameters.prompt,
                    negative: parameters.negative,
                    width: parameters.width,
                    height: parameters.height,
                    steps: parameters.steps || current.steps,
                    cfg: parameters.cfg || current.cfg,
                    seed: parameters.seed,
                  }
                : current,
            );
          })
          .catch(() => {
            setMode("edit");
            setSource(handoff.path);
          });
        break;
      default: {
        const unreachable: never = handoff;
        throw new Error(`Unknown handoff: ${String(unreachable)}`);
      }
    }
  }, [handoff, request, seen, setMode, recent]);

  useAppEvent("generate:preview", (preview) => {
    setPreviews((current) => {
      const rest = current.filter((item) => item.index !== preview.index);
      return [...rest, preview];
    });
  });

  // The result as the history holds it now; one that was deleted is no longer shown.
  const fresh = record ? (recent.recordOf(record.id) ?? record) : null;
  const gone = record !== null && recent.gone(record);
  useEffect(() => {
    if (gone) {
      setRecord(null);
    }
  }, [gone]);
  const tray = withResult(recent.items, fresh);
  // The picture of the tray that is shown alone; without one the preview shows the result, or its making.
  const lone = chosen === null ? undefined : tray.find((item) => item.picture.file === chosen);
  const shown: GeneratedRecord | null = lone ? { ...lone.record, pictures: [lone.picture] } : fresh;
  const making = busy && !lone;
  const opened = open === null ? -1 : tray.findIndex((item) => item.picture.file === open);
  useTraySwitch(root, (by) => {
    const next = stepped(tray, lone ? lone.picture.file : busy ? "" : (fresh?.pictures[0]?.file ?? ""), by);
    if (next) {
      setChosen(next.picture.file);
    }
  });
  // What the generator of the form still needs. The form stays whole either
  // way: another generator is one choice away, and so is what this one lacks.
  const lack = useGeneratorLack(
    ai,
    !request || request.provider === "none" ? (generation?.provider ?? "none") : request.provider,
    request?.model ?? "",
  );

  if (!ai || !generation || !request) {
    return null;
  }

  const provider: GenerationProvider = request.provider === "none" ? generation.provider : request.provider;
  const cloud = provider === "cloud";
  const outside = isOutside(provider);
  // The ComfyUI template this request runs; without one it is the built-in graph.
  const template = provider === "comfy" ? templateOf(templates, generation, request.template, mode) : undefined;
  const width = request.width || generation.width;
  const height = request.height || generation.height;
  const steps = request.steps || generation.steps;
  const cfg = request.cfg || generation.cfg;
  const chosenStyles = request.styles
    .map((id) => styles.find((style) => style.id === id))
    .filter((style): style is NonNullable<typeof style> => style !== undefined);
  const [styledPrompt, styledNegative] = applyStyles(request.prompt, request.negative || generation.negative, chosenStyles);
  const [finalPrompt, finalNegative] = shownRequest(styledPrompt, styledNegative, request.tuning, provider);
  const job = jobId === null ? undefined : jobs.find((item) => item.id === jobId);

  /** A result takes the preview. */
  const show = (made: GeneratedRecord) => {
    setRecord(made);
    setChosen(null);
  };

  const set = (patch: Partial<GenerateRequest>) => setRequest({ ...request, ...patch });

  /** A template brings the numbers its own fields have. */
  const chooseTemplate = (id: string, chosen: ComfyTemplate | undefined) => {
    const own = chosen?.defaults;
    set({
      template: id,
      width: own?.width || width,
      height: own?.height || height,
      steps: own?.steps || steps,
      cfg: own?.cfg || cfg,
    });
  };

  const saveUpscale = (patch: Partial<Generation>) => {
    void api
      .aiSettingsSet({ ...ai.settings, generation: { ...generation, ...patch } })
      .then(() => refreshAi())
      .catch(showError);
  };

  const rememberModel = async (nextProvider: GenerationProvider, nextModel: string, patch: Partial<GenerateRequest> = {}) => {
    const kept = nextModel || modelOf({ ...generation, provider: nextProvider });
    const currentKey = defaultsKey(provider, request.model || modelOf(generation));
    const nextKey = defaultsKey(nextProvider, kept);
    const recalled = generation.modelDefaults[nextKey];
    // A model used before brings its own; a new one of the same generator
    // keeps what is set, since the names mean the same there.
    const nextTuning = tuningOf(generation, nextProvider, kept) ?? (nextProvider === provider ? request.tuning : NO_TUNING);
    const nextGeneration = withModel(
      {
        ...generation,
        width: recalled?.width ?? width,
        height: recalled?.height ?? height,
        steps: recalled?.steps ?? steps,
        cfg: recalled?.cfg ?? cfg,
        // The numbers of the form are remembered for the model they were set for.
        modelDefaults:
          provider === "none"
            ? generation.modelDefaults
            : { ...generation.modelDefaults, [currentKey]: { width, height, steps, cfg, tuning: request.tuning } },
      },
      nextProvider,
      kept,
    );
    set({
      ...patch,
      provider: nextProvider,
      model: kept,
      width: nextGeneration.width,
      height: nextGeneration.height,
      steps: nextGeneration.steps,
      cfg: nextGeneration.cfg,
      tuning: nextTuning,
    });
    try {
      await api.aiSettingsSet({ ...ai.settings, generation: nextGeneration });
      refreshAi();
    } catch (error) {
      showError(error);
    }
  };

  const run = async (override?: Partial<GenerateRequest>, sourceOverride?: string | null) => {
    const drafted = { ...request, width, height, steps, cfg, ...override };
    const prompt = await applyPrompt.current(drafted.prompt);
    const negative = await applyNegative.current(drafted.negative);
    const next = { ...drafted, prompt, negative };
    const usedSource = sourceOverride === undefined ? (mode === "edit" ? source : "") : sourceOverride;
    if (next.prompt.trim() === "" || lack !== "") {
      return;
    }
    if (enlarge !== 0) {
      // The model is asked for before the generation, not after a long wait.
      try {
        if (!(await ensureUpscale())) {
          return;
        }
      } catch (error) {
        showError(error);
        return;
      }
    }
    setRequest(next);
    setBusy(true);
    setPreviews([]);
    setRecord(null);
    setChosen(null);
    try {
      const key = defaultsKey(next.provider === "none" ? provider : next.provider, next.model);
      await api.aiSettingsSet({
        ...ai.settings,
        // The numbers of a template are its own and are not remembered for the model.
        generation: template
          ? { ...generation, styles: next.styles }
          : {
              ...generation,
              width: next.width,
              height: next.height,
              steps: next.steps,
              cfg: next.cfg,
              styles: next.styles,
              modelDefaults: {
                ...generation.modelDefaults,
                [key]: { width: next.width, height: next.height, steps: next.steps, cfg: next.cfg, tuning: next.tuning },
              },
            },
      });
      const id = await withCloud((confirmed) =>
        api.generateStart(
          next,
          usedSource || null,
          mode === "edit" && sourceOverride === undefined ? strokes : [],
          mode === "edit" && sourceOverride === undefined && !expandEmpty(expand) ? expand : NO_EXPAND,
          confirmed,
          enlarge,
        ),
      );
      setJobId(id);
      const made = await jobResult<GeneratedRecord>(id);
      tellUpscale(made.notice, t, notify);
      show(made);
    } catch (error) {
      showError(error);
    } finally {
      setBusy(false);
      setJobId(null);
      setPreviews([]);
    }
  };

  const improve = async () => {
    try {
      const improved = await withCloud((confirmed) => api.promptImprove(request.prompt, confirmed));
      setPreviousPrompt(request.prompt);
      set({ prompt: improved });
    } catch (error) {
      showError(error);
    }
  };

  const paintDetail = (file: string) => {
    setRefining(true);
    void refine(file, setJobId)
      .then(show)
      .catch(showError)
      .finally(() => {
        setRefining(false);
        setJobId(null);
        setPreviews([]);
      });
  };

  const saveTo = async (files: string[]) => {
    const folder = await api.pickFolder();
    if (!folder) {
      return;
    }
    try {
      const written = await api.generatedExport(files, folder);
      notify(t("studio.saved", { count: written.length }));
    } catch (error) {
      showError(error);
    }
  };

  return (
    <div className="columns">
      <div className="column">
        <Section>
          <div className="studio-form-head">
            {modes}
            <ServiceStatus provider={provider} onReady={() => setStarted((count) => count + 1)} />
          </div>
          <GeneratorPicker
            provider={provider}
            model={request.model}
            refresh={started}
            lockModel={template !== undefined && !template.roles.includes("model")}
            onChange={(nextProvider, nextModel) => {
              if (nextProvider === "" || nextProvider === "none") {
                return;
              }
              void rememberModel(nextProvider, nextModel);
            }}
          />
          <GeneratorSetup lack={lack} provider={provider} onModel={(path) => void rememberModel("sdCpp", path)} />
          {provider === "comfy" && templates.some((item) => item.task === mode) ? (
            <TemplatePicker value={template?.id ?? BUILTIN_TEMPLATE} templates={templates} tasks={[mode]} onChange={chooseTemplate} />
          ) : null}
          <Field label={mode === "edit" ? t("studio.editPrompt") : t("studio.prompt")}>
            <EnglishField
              value={request.prompt}
              onChange={(prompt) => {
                setPreviousPrompt(null);
                set({ prompt });
              }}
              bind={bindPrompt}
            >
              {({ onBlur }) => (
                <TextArea
                  value={request.prompt}
                  onChange={(prompt) => {
                    setPreviousPrompt(null);
                    set({ prompt });
                  }}
                  onBlur={onBlur}
                  rows={4}
                  placeholder={t("studio.promptHint")}
                />
              )}
            </EnglishField>
          </Field>
          <div className="tool-run">
            <Button small disabled={!ai.capabilities.assistant || request.prompt.trim() === ""} title={ai.capabilities.assistant ? undefined : t("studio.improveMissing")} onClick={() => void improve()}>
              {t("studio.improve")}
            </Button>
            {previousPrompt !== null ? (
              <Button
                small
                onClick={() => {
                  set({ prompt: previousPrompt });
                  setPreviousPrompt(null);
                }}
              >
                {t("studio.improveUndo")}
              </Button>
            ) : null}
          </div>
          <StyleBar
            selected={request.styles}
            styles={styles}
            showFinal={showFinal}
            finalText={finalPrompt}
            finalNegative={finalNegative}
            onToggle={(id) => {
              const stylesOn = request.styles.includes(id) ? request.styles.filter((item) => item !== id) : [...request.styles, id];
              set({ styles: stylesOn });
            }}
            onShowFinal={setShowFinal}
            onChanged={reload}
          />
          <Field label={t("studio.aspect")}>
            {(cloud ? CLOUD_SIZES : ASPECTS.map(([ratioW, ratioH]) => [ratioW, ratioH, ...fitRatio(width, height, ratioW, ratioH)] as const)).map(
              ([ratioW, ratioH, nextWidth, nextHeight]) => (
                <Button
                  key={`${ratioW}:${ratioH}`}
                  small
                  variant={nextWidth === width && nextHeight === height ? "primary" : "default"}
                  onClick={() => set({ width: nextWidth, height: nextHeight })}
                >
                  {ratioW}:{ratioH}
                </Button>
              ),
            )}
          </Field>
          {cloud ? <p className="tool-text">{t("studio.cloudSizeHint")}</p> : null}
          <Field label={t("studio.count")}>
            <Segmented
              value={String(Math.min(4, Math.max(1, request.count)))}
              options={[1, 2, 3, 4].map((count) => ({ value: String(count), label: String(count) }))}
              onChange={(count) => set({ count: Number(count) })}
            />
          </Field>
          <Field
            label={t("studio.enlarge")}
            hint={enlarge === 0 ? undefined : enlarge === 1 ? t("studio.qualityHint") : t("studio.enlargeHint")}
          >
            <Segmented
              value={String(enlarge)}
              options={ENLARGE.map((factor) => ({
                value: String(factor),
                label: factor === 0 ? t("studio.enlargeOff") : factor === 1 ? t("studio.quality") : `×${factor}`,
              }))}
              onChange={(value) => setEnlarge(ENLARGE.find((factor) => String(factor) === value) ?? 0)}
            />
          </Field>
          {enlarge !== 0 ? (
            <UpscaleFields generation={generation} refresh={started} hideRefine={enlarge === 1} onChange={saveUpscale} />
          ) : null}
          {mode === "edit" ? (
            <>
              <Field label={t("studio.source")} hint={t("studio.sourceHint")}>
                <PathField kind="picture" value={source} onChange={setSource} />
              </Field>
              {source ? (
                <EditSource path={source} strokes={strokes} expand={expand} onStrokes={setStrokes} onExpand={setExpand} />
              ) : null}
              <Field label={t("studio.strength")} hint={t("studio.strengthHint")}>
                <Slider value={request.strength} onChange={(strength) => set({ strength })} min={0} max={1} step={0.05} reset={0.6} />
              </Field>
            </>
          ) : null}
          <ReferencesField
            value={request.references}
            taken={takesReferences(provider, template)}
            onChange={(references) => set({ references })}
          />
          {template ? null : (
            <TuningFields provider={provider} tuning={request.tuning} refresh={started} onChange={(tuning) => set({ tuning })} />
          )}
          <Advanced
            request={request}
            width={width}
            height={height}
            steps={steps}
            cfg={cfg}
            defaults={generation}
            embed={generation.embedParameters}
            onRequest={set}
            bindNegative={bindNegative}
            onSize={(nextWidth, nextHeight) => set({ width: nextWidth, height: nextHeight })}
            onEmbed={(embedParameters) => {
              void api
                .aiSettingsSet({ ...ai.settings, generation: { ...generation, embedParameters } })
                .then(() => refreshAi())
                .catch(showError);
            }}
          />
          <div className="tool-run">
            {provider === "none" ? null : (
              <Tag tone={outside ? "warning" : "ok"}>
                {td(`ai.provider.${provider}`)} · {outside ? t("ai.remote") : t("ai.local")}
              </Tag>
            )}
            <Button
              variant="primary"
              disabled={busy || refining || lack !== "" || request.prompt.trim() === "" || (mode === "edit" && source === "")}
              title={lack === "" ? undefined : t("studio.lack.run")}
              onClick={() => void run()}
            >
              {busy ? t("common.working") : mode === "edit" ? t("studio.editRun") : t("studio.generate")}
            </Button>
          </div>
          {job ? <JobRow job={job} /> : null}
          {ai.advice.slowGeneration && !outside ? <p className="tool-text">{t("studio.slow")}</p> : null}
        </Section>
      </div>
      <div className="column" ref={root}>
        {shown || making ? (
          <Results
            record={making ? null : shown}
            previews={making ? previews : []}
            busy={making}
            count={request.count}
            onOpen={(index) => setOpen(shown?.pictures[index]?.file ?? null)}
            onVariants={(item) => void run({ prompt: item.prompt, negative: item.negative, seed: null, count: 1, styles: item.styles }, null)}
            onSimilar={(item, file) => {
              setMode("edit");
              setSource(file);
              void run({ prompt: item.prompt, strength: 0.35, seed: null, count: 1 }, file);
            }}
            onEdit={(path) => {
              setMode("edit");
              setSource(path);
              setStrokes([]);
              setExpand(NO_EXPAND);
            }}
            onUpscale={(file, factor) => {
              void upscale(file, factor)
                .then((enlarged) => enlarged && show(enlarged))
                .catch(showError);
            }}
            refining={refining}
            onRefine={paintDetail}
            onEditor={openInEditor}
            onBatch={(files) => {
              addToQueue(files);
              notify(t("viewer.addedToBatch", { count: files.length }));
            }}
            onReveal={(file) => void api.revealPath(file).catch(showError)}
          />
        ) : tray.length === 0 ? (
          <EmptyState title={t("studio.emptyTitle")} text={t("studio.emptyText")} />
        ) : null}
        <RecentTray
          items={tray}
          shown={lone ? [lone.picture.file] : busy ? [] : (fresh?.pictures.map((picture) => picture.file) ?? [])}
          making={busy}
          makingShown={making}
          onPick={(item) => {
            const file = item.picture.file;
            // A second press on a picture of the result shows all its pictures again.
            const again = file === chosen && fresh !== null && fresh.pictures.length > 1 && fresh.pictures.some((picture) => picture.file === file);
            setChosen(again ? null : file);
          }}
          onMaking={() => setChosen(null)}
        />
      </div>
      {opened >= 0 ? (
        <PictureDialog
          items={tray}
          index={opened}
          onIndex={(index) => setOpen(tray[index]?.picture.file ?? null)}
          onClose={() => setOpen(null)}
          onRepeat={(item) => set({ prompt: item.prompt, negative: item.negative, styles: item.styles, seed: null })}
          onSeed={(seed) => set({ seed })}
          onVariants={(item) => void run({ prompt: item.prompt, seed: null, count: 1 }, null)}
          onSimilar={(item, file) => void run({ prompt: item.prompt, strength: 0.35, seed: null, count: 1 }, file)}
          onEdit={(path) => {
            setMode("edit");
            setSource(path);
            setStrokes([]);
            setExpand(NO_EXPAND);
          }}
          onUpscale={(file, factor) => {
            void upscale(file, factor)
              .then((enlarged) => enlarged && show(enlarged))
              .catch(showError);
          }}
          refining={refining}
          onRefine={(file) => {
            setOpen(null);
            paintDetail(file);
          }}
          onEditor={openInEditor}
          onBatch={(files) => {
            addToQueue(files);
            notify(t("viewer.addedToBatch", { count: files.length }));
          }}
          onReveal={(file) => void api.revealPath(file).catch(showError)}
          onCopy={(text) => void copyText(text).then((copied) => copied && notify(t("common.copied")))}
          onSave={(files) => void saveTo(files)}
          onDelete={(files) => {
            // The history tells what is left: the tray and the preview follow it.
            void api.generatedDelete(files).then(() => setOpen(null)).catch(showError);
          }}
          onFavorite={(file, on) => {
            void api.generatedFavorite(file, on).catch(showError);
          }}
        />
      ) : null}
      <AutoRun token={launch?.token ?? 0} onRun={() => launch && void run(launch.patch, launch.source)} />
    </div>
  );
}
