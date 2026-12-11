// The stack of pipeline steps with a form for each operation. Shared by the
// editor, the batch page and the recipe dialog.

import { useEffect, useState, type ReactNode } from "react";
import { api } from "../api";
import { useApp } from "../app/context";
import { useT } from "../i18n";
import { EnglishField } from "./EnglishField";
import { GeneratorPicker } from "./GeneratorPicker";
import { ReferencesField } from "./ReferencesField";
import { TemplatePicker } from "./TemplatePicker";
import { TuningFields } from "./TuningFields";
import { defaultsKey, isOutside, modelOf } from "../lib/generation";
import { AI_KINDS, DETAIL_STRENGTH, EDIT_STRENGTH, newStep, OP_KINDS, videoLast } from "../lib/pipeline";
import { takesReferences, templateOf, useTemplates } from "../lib/templates";
import { DEFAULT_VIDEO_PROMPT, firstSource, sourcesFor, useVideoOptions } from "../lib/video";
import type {
  AdjustOp,
  AiDetailOp,
  AiEditOp,
  AiVideoOp,
  Anchor,
  ComfyTemplate,
  ComponentKind,
  CropOp,
  FilterKind,
  FilterOp,
  GenerationProvider,
  Op,
  OpKind,
  ResizeFilter,
  ResizeMode,
  ResizeOp,
  RotateOp,
  Step,
  Stroke,
  UpscaleEngine,
  Upscaler,
  VideoSourceChoice,
  WatermarkOp,
} from "../types";
import {
  Button,
  Checkbox,
  ColorInput,
  cx,
  Field,
  NumberInput,
  Segmented,
  IconButton,
  Section,
  Select,
  Slider,
  TextArea,
  TextInput,
} from "../ui";
import { BrushIcon } from "../ui/icons";
import { PathField } from "./PathField";

const RESIZE_MODES: readonly ResizeMode[] = [
  "fit",
  "fill",
  "exact",
  "percent",
  "longSide",
  "shortSide",
  "width",
  "height",
];
const RESIZE_FILTERS: ReadonlyArray<{ value: ResizeFilter; label: string }> = [
  { value: "lanczos3", label: "Lanczos" },
  { value: "catmullRom", label: "Catmull-Rom" },
  { value: "mitchell", label: "Mitchell" },
  { value: "gaussian", label: "Gaussian" },
  { value: "hamming", label: "Hamming" },
  { value: "bilinear", label: "Bilinear" },
  { value: "box", label: "Box" },
  { value: "nearest", label: "Nearest" },
];
const ANCHORS: readonly Anchor[] = [
  "topLeft",
  "top",
  "topRight",
  "left",
  "center",
  "right",
  "bottomLeft",
  "bottom",
  "bottomRight",
];
const FILTER_KINDS: readonly FilterKind[] = [
  "sharpen",
  "blur",
  "denoise",
  "grain",
  "vignette",
  "grayscale",
  "sepia",
  "invert",
];
const ASPECTS: ReadonlyArray<[number, number]> = [
  [1, 1],
  [4, 3],
  [3, 2],
  [16, 9],
  [9, 16],
  [4, 5],
];
const ADJUST_SLIDERS = [
  "brightness",
  "contrast",
  "highlights",
  "shadows",
  "saturation",
  "vibrance",
  "temperature",
  "tint",
] as const;

let fontsRequest: Promise<string[]> | null = null;

/** Font families of the system, asked from the core once. */
function useFonts(): string[] {
  const [fonts, setFonts] = useState<string[]>([]);
  useEffect(() => {
    fontsRequest ??= api.fontsList().catch(() => []);
    let alive = true;
    void fontsRequest.then((list) => alive && setFonts(list));
    return () => {
      alive = false;
    };
  }, []);
  return fonts;
}

function FontSelect({ value, onChange }: { value: string; onChange: (font: string) => void }) {
  const { t } = useT();
  const fonts = useFonts();
  const known = value === "" || fonts.includes(value) ? fonts : [value, ...fonts];
  return (
    <Select
      value={value}
      options={[{ value: "", label: t("op.fontDefault") }, ...known.map((font) => ({ value: font, label: font }))]}
      onChange={onChange}
    />
  );
}

/** Choice among the installed models of one task. */
function ModelSelect({
  kind,
  value,
  onChange,
}: {
  kind: ComponentKind;
  value: string;
  onChange: (model: string) => void;
}) {
  const { t } = useT();
  const { ai, navigate } = useApp();
  const installed = (ai?.components ?? []).filter((component) => component.kind === kind && component.installed);
  if (ai && installed.length === 0) {
    return (
      <span className="inline-note">
        {t("op.modelMissing")}
        <Button small onClick={() => navigate("ai")}>
          {t("op.openModels")}
        </Button>
      </span>
    );
  }
  return (
    <Select
      value={value}
      options={[
        { value: "", label: t("op.modelDefault") },
        ...installed.map((component) => ({ value: component.id, label: component.name })),
      ]}
      onChange={onChange}
    />
  );
}

function ResizeForm({ op, onChange }: { op: ResizeOp; onChange: (op: Op) => void }) {
  const { t, td } = useT();
  const set = (patch: Partial<ResizeOp>) => onChange({ ...op, ...patch });
  const needsWidth = op.mode !== "percent" && op.mode !== "height";
  const needsHeight = op.mode === "fit" || op.mode === "fill" || op.mode === "exact" || op.mode === "height";
  return (
    <>
      <Field label={t("op.mode")}>
        <Select
          value={op.mode}
          options={RESIZE_MODES.map((mode) => ({ value: mode, label: td(`op.resizeMode.${mode}`) }))}
          onChange={(mode) => set({ mode })}
        />
      </Field>
      {op.mode === "percent" ? (
        <Field label={t("op.percent")}>
          <NumberInput value={op.percent} onChange={(percent) => set({ percent })} min={1} max={1000} suffix="%" />
        </Field>
      ) : (
        <Field label={t("op.size")}>
          {needsWidth ? (
            <NumberInput
              value={op.width}
              onChange={(width) => set({ width })}
              min={0}
              max={65535}
              suffix={needsHeight ? "×" : "px"}
              wide
            />
          ) : null}
          {needsHeight ? (
            <NumberInput value={op.height} onChange={(height) => set({ height })} min={0} max={65535} suffix="px" wide />
          ) : null}
        </Field>
      )}
      <Field label={t("op.resample")}>
        <Select value={op.filter} options={RESIZE_FILTERS} onChange={(filter) => set({ filter })} />
      </Field>
      <Field label="">
        <Checkbox checked={op.upscale} onChange={(upscale) => set({ upscale })} label={t("op.allowEnlarge")} />
        <Checkbox
          checked={op.gammaCorrect}
          onChange={(gammaCorrect) => set({ gammaCorrect })}
          label={t("op.gammaCorrect")}
        />
      </Field>
    </>
  );
}

function CropForm({ op, onChange }: { op: CropOp; onChange: (op: Op) => void }) {
  const { t, td } = useT();
  const set = (patch: Partial<CropOp>) => onChange({ ...op, ...patch });
  const percent = (value: number) => Math.round(value * 1000) / 10;
  return (
    <>
      <Field label={t("op.mode")}>
        <Segmented
          value={op.mode}
          options={[
            { value: "rect", label: t("op.cropRect") },
            { value: "aspect", label: t("op.cropAspect") },
          ]}
          onChange={(mode) => set({ mode })}
        />
      </Field>
      {op.mode === "rect" ? (
        <>
          <Field label={t("op.offset")}>
            <NumberInput
              value={percent(op.x)}
              onChange={(x) => set({ x: Math.min(x / 100, 1 - op.width) })}
              min={0}
              max={99}
              step={0.1}
              suffix="%"
            />
            <NumberInput
              value={percent(op.y)}
              onChange={(y) => set({ y: Math.min(y / 100, 1 - op.height) })}
              min={0}
              max={99}
              step={0.1}
              suffix="%"
            />
          </Field>
          <Field label={t("op.size")}>
            <NumberInput
              value={percent(op.width)}
              onChange={(width) => set({ width: Math.min(width / 100, 1 - op.x) })}
              min={1}
              max={100}
              step={0.1}
              suffix="%"
            />
            <NumberInput
              value={percent(op.height)}
              onChange={(height) => set({ height: Math.min(height / 100, 1 - op.y) })}
              min={1}
              max={100}
              step={0.1}
              suffix="%"
            />
          </Field>
        </>
      ) : (
        <>
          <Field label={t("op.aspect")}>
            <NumberInput value={op.aspectWidth} onChange={(aspectWidth) => set({ aspectWidth })} min={1} max={10000} />
            <NumberInput
              value={op.aspectHeight}
              onChange={(aspectHeight) => set({ aspectHeight })}
              min={1}
              max={10000}
            />
          </Field>
          <Field label="">
            {ASPECTS.map(([width, height]) => (
              <Button key={`${width}:${height}`} small onClick={() => set({ aspectWidth: width, aspectHeight: height })}>
                {width}:{height}
              </Button>
            ))}
          </Field>
          <Field label={t("op.anchor")}>
            <Select
              value={op.anchor}
              options={ANCHORS.map((anchor) => ({ value: anchor, label: td(`op.anchorKind.${anchor}`) }))}
              onChange={(anchor) => set({ anchor })}
            />
          </Field>
        </>
      )}
    </>
  );
}

function RotateForm({ op, onChange }: { op: RotateOp; onChange: (op: Op) => void }) {
  const { t } = useT();
  const set = (patch: Partial<RotateOp>) => onChange({ ...op, ...patch });
  return (
    <>
      <Field label={t("op.angle")}>
        <Slider value={op.angle} onChange={(angle) => set({ angle })} min={-180} max={180} step={0.5} reset={0} />
      </Field>
      <Field label="">
        {[-90, 90, 180].map((angle) => (
          <Button key={angle} small onClick={() => set({ angle })}>
            {angle > 0 ? `+${angle}°` : `${angle}°`}
          </Button>
        ))}
      </Field>
      <Field label="">
        <Checkbox checked={op.expand} onChange={(expand) => set({ expand })} label={t("op.expandCanvas")} />
      </Field>
      <Field label={t("op.cornerColor")}>
        <ColorInput value={op.background.slice(0, 7)} onChange={(background) => set({ background })} />
        <Checkbox
          checked={op.background.length === 9 && op.background.endsWith("00")}
          onChange={(transparent) =>
            set({ background: transparent ? `${op.background.slice(0, 7)}00` : op.background.slice(0, 7) })
          }
          label={t("op.transparent")}
        />
      </Field>
    </>
  );
}

function AdjustForm({ op, onChange }: { op: AdjustOp; onChange: (op: Op) => void }) {
  const { t, td } = useT();
  return (
    <>
      <Field label={t("op.adjust.exposure")}>
        <Slider
          value={op.exposure}
          onChange={(exposure) => onChange({ ...op, exposure })}
          min={-5}
          max={5}
          step={0.05}
          reset={0}
        />
      </Field>
      {ADJUST_SLIDERS.map((name) => (
        <Field key={name} label={td(`op.adjust.${name}`)}>
          <Slider value={op[name]} onChange={(value) => onChange({ ...op, [name]: value })} min={-100} max={100} reset={0} />
        </Field>
      ))}
    </>
  );
}

function FilterForm({ op, onChange }: { op: FilterOp; onChange: (op: Op) => void }) {
  const { t, td } = useT();
  const set = (patch: Partial<FilterOp>) => onChange({ ...op, ...patch });
  const hasRadius = op.kind === "sharpen" || op.kind === "blur" || op.kind === "denoise";
  return (
    <>
      <Field label={t("op.filter")}>
        <Select
          value={op.kind}
          options={FILTER_KINDS.map((kind) => ({ value: kind, label: td(`op.filterKind.${kind}`) }))}
          onChange={(kind) => set({ kind, radius: kind === "vignette" ? 50 : kind === "blur" ? 4 : 1 })}
        />
      </Field>
      {op.kind === "blur" ? null : (
        <Field label={t("op.amount")}>
          <Slider
            value={op.amount}
            onChange={(amount) => set({ amount })}
            min={op.kind === "vignette" ? -100 : 0}
            max={100}
            reset={50}
          />
        </Field>
      )}
      {hasRadius ? (
        <Field label={t("op.radius")}>
          <Slider value={op.radius} onChange={(radius) => set({ radius })} min={0} max={60} step={0.1} reset={1} />
        </Field>
      ) : null}
      {op.kind === "vignette" ? (
        <Field label={t("op.vignetteInner")}>
          <Slider value={op.radius} onChange={(radius) => set({ radius })} min={0} max={95} reset={50} />
        </Field>
      ) : null}
    </>
  );
}

function WatermarkForm({ op, onChange }: { op: WatermarkOp; onChange: (op: Op) => void }) {
  const { t, td } = useT();
  const set = (patch: Partial<WatermarkOp>) => onChange({ ...op, ...patch });
  return (
    <>
      <Field label={t("op.mode")}>
        <Segmented
          value={op.kind}
          options={[
            { value: "text", label: t("op.watermarkText") },
            { value: "image", label: t("op.watermarkImage") },
          ]}
          onChange={(kind) => set({ kind })}
        />
      </Field>
      {op.kind === "text" ? (
        <>
          <Field label={t("op.text")}>
            <TextInput value={op.text} onChange={(text) => set({ text })} wide />
          </Field>
          <Field label={t("op.font")}>
            <FontSelect value={op.font} onChange={(font) => set({ font })} />
          </Field>
          <Field label={t("op.textSize")} hint={t("op.shareOfShortSide")}>
            <Slider value={op.size} onChange={(size) => set({ size })} min={0.5} max={50} step={0.5} reset={5} />
            <ColorInput value={op.color} onChange={(color) => set({ color })} />
          </Field>
        </>
      ) : (
        <>
          <Field label={t("op.picture")}>
            <PathField kind="picture" value={op.image} onChange={(image) => set({ image })} />
          </Field>
          <Field label={t("op.scale")} hint={t("op.shareOfWidth")}>
            <Slider value={op.scale} onChange={(scale) => set({ scale })} min={1} max={100} reset={20} />
          </Field>
        </>
      )}
      <Field label={t("op.anchor")}>
        <Select
          value={op.anchor}
          options={ANCHORS.map((anchor) => ({ value: anchor, label: td(`op.anchorKind.${anchor}`) }))}
          onChange={(anchor) => set({ anchor })}
          disabled={op.tile}
        />
      </Field>
      <Field label={t("op.margin")}>
        <Slider value={op.margin} onChange={(margin) => set({ margin })} min={0} max={30} step={0.5} reset={3} />
      </Field>
      <Field label={t("op.opacity")}>
        <Slider value={op.opacity} onChange={(opacity) => set({ opacity })} min={0} max={100} reset={60} />
      </Field>
      <Field label={t("op.angle")}>
        <Slider value={op.rotation} onChange={(rotation) => set({ rotation })} min={-180} max={180} reset={0} />
      </Field>
      <Field label="">
        <Checkbox checked={op.tile} onChange={(tile) => set({ tile })} label={t("op.tile")} />
      </Field>
      {op.tile ? (
        <Field label={t("op.tileGap")}>
          <Slider value={op.tileGap} onChange={(tileGap) => set({ tileGap })} min={0} max={300} reset={60} />
        </Field>
      ) : null}
    </>
  );
}

/** One line beside a folded group. The full text stays on the row for a pointer. */
function oneLine(text: string): ReactNode {
  const line = text.replace(/\s+/g, " ").trim();
  return <span title={line}>{line}</span>;
}

/** An area painted with the brush: how many strokes it has, and the ways to take them back. */
function StrokesField({
  label,
  hint,
  strokes,
  onChange,
}: {
  label: string;
  hint: string;
  strokes: Stroke[];
  onChange: (strokes: Stroke[]) => void;
}) {
  const { t } = useT();
  return (
    <Field label={label} hint={hint}>
      <span>{strokes.length}</span>
      <Button small disabled={strokes.length === 0} onClick={() => onChange(strokes.slice(0, -1))}>
        {t("op.removeLast")}
      </Button>
      <Button small disabled={strokes.length === 0} onClick={() => onChange([])}>
        {t("common.clear")}
      </Button>
    </Field>
  );
}

/** Tells that a step needs an image generator when none is set up. */
function GeneratorNote() {
  const { t } = useT();
  const { ai, navigate } = useApp();
  if (!ai || ai.capabilities.generation) {
    return null;
  }
  return (
    <Field label="">
      <span className="inline-note">
        {t("op.generatorMissing")}
        <Button small onClick={() => navigate("ai")}>
          {t("op.openModels")}
        </Button>
      </span>
    </Field>
  );
}

/** The generator a step names, or none when it leaves the choice to the settings. */
function chosenProvider(provider: string): GenerationProvider | "" {
  return provider === "" ? "" : (provider as GenerationProvider);
}

/** The ComfyUI template a step runs; `undefined` is the built-in graph or another generator. */
function useStepTemplate(provider: GenerationProvider, template: string): ComfyTemplate | undefined {
  const { ai } = useApp();
  const templates = useTemplates();
  const generation = ai?.settings.generation;
  return generation && provider === "comfy" ? templateOf(templates, generation, template, "edit") : undefined;
}

/**
 * The ComfyUI template and the reference pictures of a step that changes a
 * picture. Steps saved before these existed have neither.
 */
function StepExtras({
  provider,
  template,
  references,
  onChange,
}: {
  /** The generator the step runs on: its own, or the one of the settings. */
  provider: GenerationProvider;
  template: string;
  references: readonly string[];
  onChange: (patch: { template?: string; references?: string[] }) => void;
}) {
  const templates = useTemplates();
  const running = useStepTemplate(provider, template);
  return (
    <>
      {provider === "comfy" && templates.some((item) => item.task === "edit") ? (
        <TemplatePicker value={template} templates={templates} tasks={["edit"]} allowDefault onChange={(id) => onChange({ template: id })} />
      ) : null}
      <ReferencesField value={references} taken={takesReferences(provider, running)} onChange={(next) => onChange({ references: next })} />
    </>
  );
}

function AiEditForm({ op, onChange, interactive }: { op: AiEditOp; onChange: (op: Op) => void; interactive: boolean }) {
  const { t } = useT();
  const { ai } = useApp();
  const [started, setStarted] = useState(0);
  const chosen = chosenProvider(op.provider);
  const provider: GenerationProvider = chosen === "" ? (ai?.settings.generation.provider ?? "none") : chosen;
  return (
    <>
      <GeneratorNote />
      <GeneratorPicker
        provider={chosen}
        model={op.model}
        allowDefault
        refresh={started}
        service
        onReady={() => setStarted((count) => count + 1)}
        onChange={(next, model) => onChange({ ...op, provider: next, model })}
      />
      <StepExtras
        provider={provider}
        template={op.template ?? ""}
        references={op.references ?? []}
        onChange={(patch) => onChange({ ...op, ...patch })}
      />
      <Field label={t("op.editPrompt")} hint={t("op.editPromptHint")}>
        <EnglishField value={op.prompt} onChange={(prompt) => onChange({ ...op, prompt })}>
          {({ onBlur }) => <TextArea value={op.prompt} onChange={(prompt) => onChange({ ...op, prompt })} onBlur={onBlur} rows={3} />}
        </EnglishField>
      </Field>
      <StrokesField
        label={t("op.editArea")}
        hint={interactive ? t("op.editAreaHint") : t("op.drawInEditor")}
        strokes={op.strokes}
        onChange={(strokes) => onChange({ ...op, strokes })}
      />
      <Field label={t("op.editStrength")} hint={t("op.editStrengthHint")}>
        <Slider value={op.strength} onChange={(strength) => onChange({ ...op, strength })} min={5} max={100} reset={EDIT_STRENGTH} />
      </Field>
    </>
  );
}

/**
 * A clip made once the picture of the stack is written. The lists hold what
 * the source of the step takes; "as the source has it" leaves a value to it.
 */
function AiVideoForm({ op, onChange }: { op: AiVideoOp; onChange: (op: Op) => void }) {
  const { t, td } = useT();
  const { navigate } = useApp();
  const { sources } = useVideoOptions();
  const having = sourcesFor(sources, op.task);
  const named = having.some((item) => item.source === op.source);
  // A step that names no source runs on the first one that is ready.
  const running = named ? op.source : firstSource(sources, op.task);
  const place = having.find((item) => item.source === running);
  const choice = place?.tasks.find((item) => item.task === op.task);
  const auto = t("op.videoAuto");
  const durations = choice?.durations ?? [];
  const aspects = choice?.aspects ?? [];
  const resolutions = choice?.resolutions ?? [];
  // ComfyUI has templates and the engine has models; a service has neither.
  const templates = place?.source === "comfy" || place?.source === "builtin" ? (choice?.templates ?? []) : [];
  /** Another task or source has other lists, so the values go back to its own. */
  const reset = { template: "", duration: 0, aspect: "", resolution: "" };
  const sourceName = (item: VideoSourceChoice) => (item.source === "builtin" ? t("studio.video.builtin") : item.name);
  // The engine without a model is prepared in the same place as the engine itself.
  const lack = choice && place?.source === "builtin" && choice.missing === "kit" ? "engine" : (choice?.missing ?? "");

  return (
    <>
      <Field label={t("op.videoTask")} hint={op.task === "text" ? t("op.videoTextHint") : t("op.videoImageHint")}>
        <Segmented
          value={op.task}
          options={[
            { value: "image", label: t("studio.video.task.image") },
            { value: "text", label: t("studio.video.task.text") },
          ]}
          onChange={(task) =>
            onChange({ ...op, ...reset, task, prompt: op.prompt === DEFAULT_VIDEO_PROMPT[op.task] ? DEFAULT_VIDEO_PROMPT[task] : op.prompt })
          }
        />
      </Field>
      <Field label={t("op.videoSource")} hint={named ? undefined : place ? t("op.videoSourceFirst", { name: sourceName(place) }) : undefined}>
        <Select
          value={named ? op.source : ""}
          options={[{ value: "", label: t("op.videoSourceAuto") }, ...having.map((item) => ({ value: item.source as string, label: sourceName(item) }))]}
          onChange={(source) => onChange({ ...op, ...reset, source })}
        />
      </Field>
      {!choice || choice.missing !== "" ? (
        <Field label="">
          <span className="inline-note">
            {choice ? td(`op.videoMissing.${lack}`) : t("op.videoMissing.none")}
            <Button small onClick={() => navigate(choice && lack !== "kit" ? "studio" : "ai")}>
              {choice && lack !== "kit" ? t("op.videoOpenStudio") : t("op.openModels")}
            </Button>
          </span>
        </Field>
      ) : null}
      {templates.length > 1 ? (
        <Field label={place?.source === "builtin" ? t("studio.video.model") : t("studio.video.template")}>
          <Select
            value={templates.some((item) => item.id === op.template) ? op.template : ""}
            options={[{ value: "", label: templates[0]?.name ?? auto }, ...templates.slice(1).map((item) => ({ value: item.id, label: item.name }))]}
            onChange={(template) => onChange({ ...op, template })}
          />
        </Field>
      ) : null}
      <Field label={t("studio.prompt")} hint={t("op.videoPromptHint")}>
        <EnglishField value={op.prompt} onChange={(prompt) => onChange({ ...op, prompt })}>
          {({ onBlur }) => (
            <TextArea
              value={op.prompt}
              onChange={(prompt) => onChange({ ...op, prompt })}
              onBlur={onBlur}
              rows={3}
              placeholder={DEFAULT_VIDEO_PROMPT[op.task]}
            />
          )}
        </EnglishField>
      </Field>
      {durations.length > 0 ? (
        <Field label={t("studio.video.duration")}>
          <Select
            value={durations.includes(op.duration) ? String(op.duration) : "0"}
            options={[
              { value: "0", label: auto },
              ...durations.map((seconds) => ({ value: String(seconds), label: t("studio.video.seconds", { count: seconds }) })),
            ]}
            onChange={(seconds) => onChange({ ...op, duration: Number(seconds) })}
          />
        </Field>
      ) : null}
      {aspects.length > 0 ? (
        <Field label={t("studio.aspect")}>
          <Select
            value={aspects.includes(op.aspect) ? op.aspect : ""}
            options={[{ value: "", label: auto }, ...aspects.map((item) => ({ value: item, label: item }))]}
            onChange={(aspect) => onChange({ ...op, aspect })}
          />
        </Field>
      ) : null}
      {resolutions.length > 0 ? (
        <Field label={t("studio.video.resolution")}>
          <Select
            value={resolutions.includes(op.resolution) ? op.resolution : ""}
            options={[{ value: "", label: auto }, ...resolutions.map((item) => ({ value: item, label: item }))]}
            onChange={(resolution) => onChange({ ...op, resolution })}
          />
        </Field>
      ) : null}
      <p className="tool-text">{t("op.videoNote")}</p>
    </>
  );
}

/** Sent when the detail step names nothing. The same words are sent by `pixelit-ai`. */
const DETAIL_PROMPT = "highly detailed, sharp focus, intricate details";

function AiDetailForm({
  op,
  onChange,
  interactive,
  file,
  painting = false,
  onPaint,
  brush,
}: {
  op: AiDetailOp;
  onChange: (op: Op) => void;
  interactive: boolean;
  file?: string;
  /** This step's area is being painted. */
  painting?: boolean;
  /** Turns that brush on or off. Absent where there is no picture to paint. */
  onPaint?: () => void;
  /** The brush width, in percent of the short side. Absent away from the editor. */
  brush?: { value: number; min: number; max: number; step: number; reset: number; onChange: (value: number) => void };
}) {
  const { t } = useT();
  const { ai, notify, showError } = useApp();
  const [started, setStarted] = useState(0);
  const generation = ai?.settings.generation;
  const chosen = chosenProvider(op.provider);
  // The generator the step runs on: its own, or the one of the settings.
  const provider: GenerationProvider = chosen === "" ? (generation?.provider ?? "none") : chosen;
  const model = op.model || (generation ? modelOf({ ...generation, provider }) : "");
  const remembered = generation?.modelDefaults[defaultsKey(provider, model)];
  const stepTemplate = useStepTemplate(provider, op.template ?? "");
  const set = (patch: Partial<AiDetailOp>) => onChange({ ...op, ...patch });

  /** Takes the request the picture was generated with, when the file keeps one. */
  const fromFile = async (tell: boolean) => {
    if (!file) {
      return;
    }
    try {
      const found = await api.pictureParameters(file);
      if (!found || found.prompt.trim() === "") {
        if (tell) {
          notify(t("op.promptFromFileNone"));
        }
        return;
      }
      set({
        prompt: found.prompt,
        negative: found.negative || op.negative,
        steps: found.steps || op.steps,
        cfg: found.cfg || op.cfg,
      });
    } catch (error) {
      if (tell) {
        showError(error);
      }
    }
  };

  useEffect(() => {
    // A generated picture says itself what it shows, so a new step starts from that.
    if (op.prompt === "" && op.negative === "" && op.steps === 0 && op.cfg === 0) {
      void fromFile(false);
    }
    // Asked once for a file, not after every change of the step.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [file]);

  const pass = !isOutside(provider) && provider !== "none" ? generation : undefined;
  const passSummary = pass
    ? `${op.strength} · ${op.steps || pass.steps} · ${op.cfg || pass.cfg}`
    : String(op.strength);

  return (
    <>
      <GeneratorNote />
      <GeneratorPicker
        provider={chosen}
        model={op.model}
        allowDefault
        refresh={started}
        service
        onReady={() => setStarted((count) => count + 1)}
        onChange={(next, nextModel) => set({ provider: next, model: nextModel })}
      />
      <StepExtras provider={provider} template={op.template ?? ""} references={op.references ?? []} onChange={set} />
      <Section
        title={t("studio.prompt")}
        collapsible
        defaultOpen={false}
        summary={oneLine(op.prompt.trim() || DETAIL_PROMPT)}
      >
        <p className="tool-text">{t("op.detailAbout")}</p>
        <Field label={t("op.detailPrompt")} hint={t("op.detailPromptHint", { prompt: DETAIL_PROMPT })}>
          <EnglishField value={op.prompt} onChange={(prompt) => set({ prompt })}>
            {({ onBlur }) => (
              <TextArea value={op.prompt} onChange={(prompt) => set({ prompt })} onBlur={onBlur} placeholder={DETAIL_PROMPT} rows={3} />
            )}
          </EnglishField>
        </Field>
        {file ? (
          <Field label="">
            <Button small title={t("op.promptFromFileHint")} onClick={() => void fromFile(true)}>
              {t("op.promptFromFile")}
            </Button>
          </Field>
        ) : null}
        <Field label={t("studio.negative")}>
          <EnglishField value={op.negative} onChange={(negative) => set({ negative })}>
            {({ onBlur }) => (
              <TextInput
                value={op.negative}
                onChange={(negative) => set({ negative })}
                onBlur={onBlur}
                placeholder={generation?.negative}
                wide
              />
            )}
          </EnglishField>
        </Field>
      </Section>
      <Section
        title={t("op.editArea")}
        collapsible
        defaultOpen={painting}
        summary={oneLine(op.strokes.length === 0 ? t("op.detailWhole") : String(op.strokes.length))}
      >
        {onPaint ? (
          <Field label={t("editor.brush")} hint={painting ? t("editor.brushHint") : undefined}>
            <IconButton label={t("editor.editArea")} variant={painting ? "primary" : "default"} onClick={onPaint}>
              <BrushIcon />
            </IconButton>
            {brush ? (
              <Slider
                value={brush.value}
                onChange={brush.onChange}
                min={brush.min}
                max={brush.max}
                step={brush.step}
                reset={brush.reset}
              />
            ) : null}
          </Field>
        ) : null}
        <StrokesField
          label=""
          hint={interactive ? t("op.detailAreaHint") : t("op.drawInEditor")}
          strokes={op.strokes}
          onChange={(strokes) => set({ strokes })}
        />
      </Section>
      <Section title={t("studio.upscaleStrength")} collapsible defaultOpen={false} summary={oneLine(passSummary)}>
        <Field label={t("studio.upscaleStrength")} hint={t("op.detailStrengthHint")}>
          <Slider value={op.strength} onChange={(strength) => set({ strength })} min={5} max={100} reset={DETAIL_STRENGTH} />
        </Field>
        {pass ? (
          <>
            <Field label={t("studio.steps")}>
              <Slider value={op.steps || pass.steps} onChange={(steps) => set({ steps })} min={1} max={150} reset={pass.steps} />
            </Field>
            <Field label={t("studio.cfg")} hint={t("studio.cfgHint")}>
              <Slider value={op.cfg || pass.cfg} onChange={(cfg) => set({ cfg })} min={1} max={30} step={0.5} reset={pass.cfg} />
            </Field>
            {remembered ? (
              <Field label="">
                <Button
                  small
                  title={t("op.asInStudioHint")}
                  onClick={() => set({ steps: remembered.steps, cfg: remembered.cfg, tuning: remembered.tuning })}
                >
                  {t("op.asInStudio")}
                </Button>
              </Field>
            ) : null}
          </>
        ) : null}
      </Section>
      {stepTemplate ? null : (
        <TuningFields provider={provider} tuning={op.tuning} refresh={started} onChange={(tuning) => set({ tuning })} />
      )}
      <DetailUpscaler
        upscaler={op.upscaler ?? ""}
        factor={op.factor ?? 0}
        refine={op.refine ?? false}
        onChange={(upscaler, factor, refine) => set({ upscaler, factor, refine })}
      />
    </>
  );
}

function engineMark(engine: UpscaleEngine): string {
  switch (engine) {
    case "builtin":
    case "file":
      return "";
    case "onnx":
      return "ONNX";
    case "comfy":
      return "ComfyUI";
    case "forge":
      return "Forge";
    default: {
      const unreachable: never = engine;
      return unreachable;
    }
  }
}

/** The upscaler of a detail step. No choice leaves the generator on its own. */
function DetailUpscaler({
  upscaler,
  factor,
  refine,
  onChange,
}: {
  upscaler: string;
  factor: number;
  refine: boolean;
  onChange: (upscaler: string, factor: number, refine: boolean) => void;
}) {
  const { t } = useT();
  const [models, setModels] = useState<Upscaler[]>([]);
  const [busy, setBusy] = useState(false);
  const active = factor >= 1;
  const selected = active ? upscaler.trim() || "builtin" : "none";

  const load = () => {
    setBusy(true);
    api
      .upscalersList()
      .then(setModels)
      .catch(() => setModels([]))
      .finally(() => setBusy(false));
  };

  useEffect(() => {
    load();
  }, []);

  const known = selected === "none" || selected === "builtin" || models.some((item) => item.id === selected);
  const listed = models.map((item) => {
    const mark = engineMark(item.engine);
    const name = mark ? `${item.name} · ${mark}` : item.name;
    const blocked = !item.available && item.engine !== "builtin";
    return {
      value: item.id,
      label: blocked ? `${name} — ${t("studio.upscalerNeedsServer")}` : name,
      disabled: blocked,
    };
  });
  const options = [
    { value: "none", label: t("op.detailUpscalerNone"), disabled: false },
    ...(known ? [] : [{ value: selected, label: selected.replace(/^[^:]+:/, ""), disabled: false }]),
    ...listed,
  ];
  if (!options.some((item) => item.value === "builtin")) {
    options.splice(1, 0, { value: "builtin", label: t("studio.upscalerBuiltin"), disabled: false });
  }

  const size = factor >= 4 ? "4×" : factor === 1 ? t("op.detailSameSize") : "2×";
  const modelName =
    selected === "builtin"
      ? t("studio.upscalerBuiltin")
      : (models.find((item) => item.id === selected)?.name ?? selected.replace(/^[^:]+:/, ""));
  const summary = active
    ? [modelName, size, refine ? t("op.detailRefine") : ""].filter((part) => part !== "").join(" · ")
    : t("op.detailUpscalerNone");

  return (
    <Section title={t("op.detailUpscaler")} collapsible defaultOpen={false} summary={oneLine(summary)}>
      <Field label={t("op.detailUpscaler")} hint={known ? t("op.detailUpscalerHint") : t("studio.upscalerMissing")}>
        <Select
          value={options.some((item) => item.value === selected) ? selected : "builtin"}
          options={options}
          disabled={busy && models.length === 0}
          onChange={(value) => {
            if (value === "none") {
              onChange("", 0, false);
              return;
            }
            if (!active) {
              onChange(value, 1, false);
              return;
            }
            const kept = factor >= 4 ? 4 : factor === 1 ? 1 : 2;
            onChange(value, kept, refine);
          }}
        />
        <Button small disabled={busy} onClick={load}>
          {t("studio.refreshModels")}
        </Button>
      </Field>
      {active ? (
        <>
          <Field label={t("op.factor")}>
            <Segmented
              value={factor >= 4 ? "4" : factor === 1 ? "1" : "2"}
              options={[
                { value: "1", label: t("op.detailSameSize") },
                { value: "2", label: "2×" },
                { value: "4", label: "4×" },
              ]}
              onChange={(next) => {
                const chosen = Number(next);
                const name = selected === "builtin" ? "builtin" : upscaler;
                onChange(name, chosen, chosen !== 1);
              }}
            />
          </Field>
          <Field label="">
            <Checkbox checked={refine} onChange={(next) => onChange(selected === "builtin" ? "builtin" : upscaler, factor, next)} label={t("op.detailRefine")} />
          </Field>
        </>
      ) : null}
    </Section>
  );
}

interface OpFormProps {
  op: Op;
  onChange: (op: Op) => void;
  /** The host has a canvas to draw shapes and masks on. */
  interactive: boolean;
  /** The file the steps are tried on, when the host works on one. */
  file?: string;
}

function OpForm({
  op,
  onChange,
  interactive,
  file,
  painting,
  onPaint,
  brush,
}: OpFormProps & {
  painting?: boolean;
  onPaint?: () => void;
  brush?: { value: number; min: number; max: number; step: number; reset: number; onChange: (value: number) => void };
}) {
  const { t } = useT();
  switch (op.type) {
    case "resize":
      return <ResizeForm op={op} onChange={onChange} />;
    case "crop":
      return <CropForm op={op} onChange={onChange} />;
    case "rotate":
      return <RotateForm op={op} onChange={onChange} />;
    case "flip":
      return (
        <Field label="">
          <Checkbox
            checked={op.horizontal}
            onChange={(horizontal) => onChange({ ...op, horizontal })}
            label={t("op.flipHorizontal")}
          />
          <Checkbox
            checked={op.vertical}
            onChange={(vertical) => onChange({ ...op, vertical })}
            label={t("op.flipVertical")}
          />
        </Field>
      );
    case "adjust":
      return <AdjustForm op={op} onChange={onChange} />;
    case "filter":
      return <FilterForm op={op} onChange={onChange} />;
    case "watermark":
      return <WatermarkForm op={op} onChange={onChange} />;
    case "annotate":
      return (
        <Field label={t("op.shapes")} hint={interactive ? t("op.drawHint") : t("op.drawInEditor")}>
          <span>{op.shapes.length}</span>
          <Button small disabled={op.shapes.length === 0} onClick={() => onChange({ ...op, shapes: op.shapes.slice(0, -1) })}>
            {t("op.removeLast")}
          </Button>
          <Button small disabled={op.shapes.length === 0} onClick={() => onChange({ ...op, shapes: [] })}>
            {t("common.clear")}
          </Button>
        </Field>
      );
    case "removeBackground":
      return (
        <>
          <Field label={t("op.model")}>
            <ModelSelect kind="background" value={op.model} onChange={(model) => onChange({ ...op, model })} />
          </Field>
          <Field label={t("op.newBackground")}>
            <Checkbox
              checked={op.background === null}
              onChange={(transparent) => onChange({ ...op, background: transparent ? null : "#ffffff" })}
              label={t("op.transparent")}
            />
            {op.background === null ? null : (
              <ColorInput value={op.background} onChange={(background) => onChange({ ...op, background })} />
            )}
          </Field>
          {interactive || op.keep.length > 0 ? (
            <StrokesField
              label={t("op.keep")}
              hint={interactive ? t("op.keepHint") : t("op.drawInEditor")}
              strokes={op.keep}
              onChange={(keep) => onChange({ ...op, keep })}
            />
          ) : null}
        </>
      );
    case "upscale":
      return (
        <>
          <Field label={t("op.model")}>
            <ModelSelect kind="upscale" value={op.model} onChange={(model) => onChange({ ...op, model })} />
          </Field>
          <Field label={t("op.factor")}>
            <Segmented
              value={String(op.factor)}
              options={[
                { value: "2", label: "2×" },
                { value: "4", label: "4×" },
              ]}
              onChange={(factor) => onChange({ ...op, factor: Number(factor) })}
            />
          </Field>
        </>
      );
    case "restoreFaces":
      return (
        <>
          <Field label={t("op.model")}>
            <ModelSelect kind="faces" value={op.model} onChange={(model) => onChange({ ...op, model })} />
          </Field>
          <Field label={t("op.strength")}>
            <Slider value={op.strength} onChange={(strength) => onChange({ ...op, strength })} min={0} max={100} reset={80} />
          </Field>
        </>
      );
    case "inpaint":
      return (
        <>
          <StrokesField
            label={t("op.mask")}
            hint={interactive ? t("op.maskHint") : t("op.drawInEditor")}
            strokes={op.strokes}
            onChange={(strokes) => onChange({ ...op, strokes })}
          />
          {op.prompt === "" ? (
            <Field label={t("op.model")}>
              <ModelSelect kind="inpaint" value={op.model} onChange={(model) => onChange({ ...op, model })} />
            </Field>
          ) : (
            // Recipes made before the "AI edit" step keep their prompt; new ones use that step.
            <Field label={t("op.prompt")} hint={t("op.promptHint")}>
              <TextInput value={op.prompt} onChange={(prompt) => onChange({ ...op, prompt })} wide />
            </Field>
          )}
        </>
      );
    case "aiEdit":
      return <AiEditForm op={op} onChange={onChange} interactive={interactive} />;
    case "aiDetail":
      return (
        <AiDetailForm
          op={op}
          onChange={onChange}
          interactive={interactive}
          file={file}
          painting={painting}
          onPaint={onPaint}
          brush={brush}
        />
      );
    case "aiVideo":
      return <AiVideoForm op={op} onChange={onChange} />;
    default: {
      const unreachable: never = op;
      return unreachable;
    }
  }
}

/** Whether the step paints an area with the brush. */
function isBrushStep(op: Op): boolean {
  return op.type === "inpaint" || op.type === "aiEdit" || op.type === "aiDetail" || op.type === "removeBackground";
}

interface StepsEditorProps {
  steps: Step[];
  onChange: (steps: Step[]) => void;
  /** The step whose form is open. Without it the list keeps the choice itself. */
  selected?: string | null;
  onSelect?: (id: string | null) => void;
  /** Controls the host adds to the open step, such as the tools of a canvas. */
  extra?: (step: Step) => ReactNode;
  /** What the host puts under the form of the open step, such as the button that runs it. */
  footer?: (step: Step) => ReactNode;
  interactive?: boolean;
  /** The file the steps are tried on: a step may read what the file says about itself. */
  file?: string;
  /** The step whose brush is on, when the host paints on the picture. */
  painting?: string | null;
  /** Turns that brush on or off. Present only where a picture can be painted. */
  onPaint?: (id: string) => void;
  /** The brush width while a detail step's area is open. */
  brush?: { value: number; min: number; max: number; step: number; reset: number; onChange: (value: number) => void };
}

export function StepsEditor({
  steps,
  onChange,
  selected,
  onSelect,
  extra,
  footer,
  interactive = false,
  file,
  painting = null,
  onPaint,
  brush,
}: StepsEditorProps) {
  const { t, td } = useT();
  const [own, setOwn] = useState<string | null>(null);
  const open = selected === undefined ? own : selected;
  const select = (id: string | null) => {
    setOwn(id);
    onSelect?.(id);
  };

  const replace = (id: string, patch: Partial<Step>) =>
    onChange(steps.map((step) => (step.id === id ? { ...step, ...patch } : step)));

  /** The clip step stays at the end, and no step moves past it. */
  const fixed = (index: number) => steps[index]?.op.type === "aiVideo";

  const move = (index: number, shift: number) => {
    const target = index + shift;
    if (target < 0 || target >= steps.length || fixed(index) || fixed(target)) {
      return;
    }
    const next = [...steps];
    [next[index], next[target]] = [next[target], next[index]];
    onChange(next);
  };

  const add = (kind: OpKind) => {
    // One picture makes one clip: the step that is here is opened instead.
    const clip = kind === "aiVideo" ? steps.find((step) => step.op.type === "aiVideo") : undefined;
    if (clip) {
      select(clip.id);
      return;
    }
    const step = newStep(kind);
    onChange(videoLast([...steps, step]));
    select(step.id);
  };

  return (
    <div className="steps">
      {steps.length === 0 ? <div className="steps-empty">{t("steps.empty")}</div> : null}
      {steps.map((step, index) => {
        const isOpen = step.id === open;
        return (
          <div key={step.id} className={cx("step", isOpen && "step-open", !step.enabled && "step-off")}>
            <div className="step-head">
              <input
                type="checkbox"
                checked={step.enabled}
                title={t("steps.enabled")}
                onChange={(event) => replace(step.id, { enabled: event.target.checked })}
              />
              <button type="button" className="step-title" onClick={() => select(isOpen ? null : step.id)}>
                {td(`ops.${step.op.type}`)}
                {AI_KINDS.includes(step.op.type) ? <span className="step-badge">AI</span> : null}
              </button>
              {onPaint && isBrushStep(step.op) && step.op.type !== "aiDetail" ? (
                <IconButton
                  label={t("editor.brush")}
                  variant={painting === step.id ? "primary" : "default"}
                  disabled={!step.enabled}
                  onClick={() => onPaint(step.id)}
                >
                  <BrushIcon />
                </IconButton>
              ) : null}
              <Button small variant="ghost" disabled={index === 0 || fixed(index)} title={t("steps.up")} onClick={() => move(index, -1)}>
                ↑
              </Button>
              <Button
                small
                variant="ghost"
                disabled={index === steps.length - 1 || fixed(index) || fixed(index + 1)}
                title={t("steps.down")}
                onClick={() => move(index, 1)}
              >
                ↓
              </Button>
              <Button
                small
                variant="ghost"
                title={t("common.remove")}
                onClick={() => {
                  onChange(steps.filter((item) => item.id !== step.id));
                  if (isOpen) {
                    select(null);
                  }
                }}
              >
                ✕
              </Button>
            </div>
            {isOpen ? (
              <div className="step-body">
                {extra?.(step)}
                <OpForm
                  op={step.op}
                  onChange={(op) => replace(step.id, { op })}
                  interactive={interactive}
                  file={file}
                  painting={painting === step.id}
                  onPaint={onPaint ? () => onPaint(step.id) : undefined}
                  brush={step.op.type === "aiDetail" ? brush : undefined}
                />
                {footer?.(step)}
              </div>
            ) : null}
          </div>
        );
      })}
      <select
        className="input select steps-add"
        value=""
        onChange={(event) => {
          if (event.target.value !== "") {
            add(event.target.value as OpKind);
          }
        }}
      >
        <option value="">{t("steps.add")}</option>
        {OP_KINDS.map((kind) => (
          <option key={kind} value={kind}>
            {td(`ops.${kind}`)}
          </option>
        ))}
      </select>
    </div>
  );
}
