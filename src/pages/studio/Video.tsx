// The video form: what a clip is made from, where it is made, and the
// fields that source takes for that task. Beside the form stand the clips
// made since the program was opened: the one chosen among them plays, with
// its storyboard under the player when it belongs to one.

import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { api } from "../../api";
import { useAppEvent } from "../../api/events";
import { previewUrl } from "../../api/urls";
import { useApp } from "../../app/context";
import { EnglishField } from "../../components/EnglishField";
import { JobRow } from "../../components/JobsPanel";
import { PathField } from "../../components/PathField";
import { useT } from "../../i18n";
import { copyText } from "../../lib/clipboard";
import { isMac } from "../../lib/platform";
import {
  CLIP_EXTENSIONS,
  DEFAULT_VIDEO_PROMPT,
  VIDEO_TASKS,
  firstSource,
  isClip,
  sourceOf,
  sourcesFor,
  useVideoOptions,
} from "../../lib/video";
import type { GeneratedRecord, Sequence, VideoRequest, VideoSource, VideoSourceChoice, VideoTask } from "../../types";
import { Button, EmptyState, Field, NumberInput, Section, Segmented, Select, Tag, TextArea, TextInput } from "../../ui";
import { HostKey } from "../ai/Loads";
import { AutoRun } from "./AutoRun";
import { ClipDialog } from "./ClipDialog";
import { ClipPlayer, type ClipHandle } from "./ClipPlayer";
import { useClipActions } from "./clips";
import { EnhanceDialog } from "./Enhance";
import type { StudioHandoff } from "./handoff";
import { KitSetup } from "./KitSetup";
import { LocalVideo } from "./LocalVideo";
import { usePlayback } from "./playback";
import { RecentTray, stepped, useRecent, useTraySwitch, withResult } from "./Recent";
import { ServiceStatus } from "./Service";
import { Storyboard, type StoryboardHandle } from "./Storyboard";

/** The piece the form is about to add to a storyboard, and the frame it starts from. */
interface Continues {
  /** The storyboard and its name. */
  id: string;
  name: string;
  /** The piece the frame comes from, and where the kept part of that piece ends. */
  from: string;
  endMs: number;
  frame: string;
  /** What happened in that piece. */
  before: string;
}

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
  /** Set while the picture of the form is the frame the next piece of a storyboard starts from. */
  continues: Continues | null;
  /** What happens in that piece, as the user writes it. */
  next: string;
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
  continues: null,
  next: "",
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

/** Whether a storyboard has a clip: as a piece, or as the clip its pieces were joined into. */
function holds(sequence: Sequence, file: string): boolean {
  return sequence.built === file || sequence.pieces.some((piece) => piece.file === file);
}

/** Whether a clip was made by a source for a request, so the request can be asked again. */
function remade(record: GeneratedRecord): boolean {
  return record.service !== "trim" && record.service !== "join" && record.service !== "enhance";
}

export function Video({ handoff, modes }: { handoff: StudioHandoff | null; modes: ReactNode }) {
  const { t, td } = useT();
  const { ai, jobs, jobResult, navigate, notify, showError, withCloud, confirm, refreshAi } = useApp();
  const { sources, reload } = useVideoOptions();
  const { reveal, saveAs, frameToEditor, withMedia } = useClipActions();
  const [draft, setDraft] = useState<Draft>(EMPTY);
  // The storyboard under the player, and every storyboard there is: a clip
  // chosen in the tray brings its own.
  const [board, setBoard] = useState<Sequence | null>(null);
  const [boards, setBoards] = useState<Sequence[]>([]);
  const [enhancing, setEnhancing] = useState<string | null>(null);
  const [jobId, setJobId] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  // The clip made last, until the history tells it.
  const [record, setRecord] = useState<GeneratedRecord | null>(null);
  // The preview shows the clip that is being made in the place of the chosen one.
  const [ahead, setAhead] = useState(false);
  // The clip the dialog shows.
  const [open, setOpen] = useState<string | null>(null);
  const [seen, setSeen] = useState(0);
  const [launch, setLaunch] = useState(0);
  // Counts the requests of a chosen clip that are asked again.
  const [again, setAgain] = useState(0);
  const player = useRef<ClipHandle>(null);
  const strip = useRef<StoryboardHandle>(null);
  const root = useRef<HTMLDivElement>(null);
  // What the player shows: the clip chosen by itself, or the whole storyboard.
  const show = usePlayback(board, player);
  const recent = useRecent("clip");
  // The field for the text of the next piece, and the count of the times it was asked for.
  const nextField = useRef<HTMLDivElement>(null);
  const [asking, setAsking] = useState(0);
  const applyPrompt = useRef<(text: string) => Promise<string>>(async (text) => text);
  const applyNegative = useRef<(text: string) => Promise<string>>(async (text) => text);
  const bindPrompt = useCallback((apply: (text: string) => Promise<string>) => {
    applyPrompt.current = apply;
  }, []);
  const bindNegative = useCallback((apply: (text: string) => Promise<string>) => {
    applyNegative.current = apply;
  }, []);

  /**
   * Opens the form for the next piece of a clip: from the frame its storyboard ends with, with the source
   * and the settings the piece before was made with. The storyboard is shown at once, the piece to be made
   * at its end, and the form asks what happens in it.
   */
  const continueFrom = async (file: string) => {
    try {
      const found = await withMedia(() => api.videoContinue(file));
      const made = found.record;
      const service = sourceOf(made?.service);
      const last = found.sequence.pieces[found.sequence.pieces.length - 1];
      setBoard(found.sequence);
      setAhead(false);
      show.show(last?.file ?? file);
      setDraft((current) => ({
        ...current,
        task: "image",
        image: found.frame,
        continues: {
          id: found.sequence.id,
          name: found.name,
          from: last?.file ?? file,
          endMs: last?.endMs ?? 0,
          frame: found.frame,
          before: found.prompt,
        },
        // A text already written for this storyboard stays.
        next: current.continues?.id === found.sequence.id ? current.next : "",
        chosen: service === "" ? current.chosen : { ...current.chosen, image: service },
        negative: made?.negative ?? current.negative,
        duration: made?.duration ?? current.duration,
        resolution: made?.resolution ?? current.resolution,
        seed: null,
        template: made?.template ?? current.template,
      }));
      setAsking((count) => count + 1);
    } catch (error) {
      showError(error);
    }
  };

  // The text of the next piece is what the form waits for: its field takes the cursor.
  useEffect(() => {
    if (asking === 0) {
      return;
    }
    const field = nextField.current?.querySelector("textarea");
    field?.focus();
    field?.scrollIntoView({ block: "nearest" });
  }, [asking]);

  /** Shows the storyboard a clip belongs to, with the whole of it on the player; a clip without one starts its own. */
  const openBoard = async (file: string) => {
    try {
      setBoard(await api.sequenceOpen(file));
      setAhead(false);
      show.showWhole();
    } catch (error) {
      showError(error);
    }
  };

  /** Fills the form with the request a clip was made with. */
  const take = (made: GeneratedRecord) => {
    const task: VideoTask = made.task === "image" || made.task === "clip" ? made.task : "text";
    const service = sourceOf(made.service);
    setDraft((current) => ({
      ...current,
      task,
      continues: null,
      chosen: service === "" ? current.chosen : { ...current.chosen, [task]: service },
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
  };

  // The handoff is taken once; what it starts is read as it is at that moment.
  const taking = useRef({ continueFrom, openBoard, showError, show: show.show, add: recent.add });
  taking.current = { continueFrom, openBoard, showError, show: show.show, add: recent.add };

  useEffect(() => {
    if (!handoff || handoff.token === seen) {
      return;
    }
    setSeen(handoff.token);
    switch (handoff.kind) {
      case "video":
        take(handoff.record);
        if (handoff.run) {
          setLaunch(handoff.token);
        }
        break;
      // A clip of the history a form is handed stands in the tray from then on.
      case "clip":
        setDraft((current) => ({ ...current, task: "clip", clip: handoff.path }));
        taking.current.add(handoff.path);
        setAhead(false);
        taking.current.show(handoff.path);
        break;
      case "continue":
        taking.current.add(handoff.path);
        void taking.current.continueFrom(handoff.path);
        break;
      case "storyboard":
        taking.current.add(handoff.path);
        void taking.current.openBoard(handoff.path);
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

  useEffect(() => {
    api
      .sequencesList()
      .then(setBoards)
      .catch(() => undefined);
  }, []);
  // The storyboard on the screen follows what happens to it elsewhere; a clip that was
  // deleted is told as gone in the storyboards that have it.
  const loadBoards = () => {
    void api
      .sequencesList()
      .then((found) => {
        setBoards(found);
        setBoard((current) => (current ? (found.find((item) => item.id === current.id) ?? null) : null));
      })
      .catch(() => undefined);
  };
  useAppEvent("sequences:changed", loadBoards);
  useAppEvent("generated:changed", loadBoards);

  const set = (patch: Partial<Draft>) => setDraft((current) => ({ ...current, ...patch }));
  const sourceName = (item: VideoSourceChoice) => (item.source === "builtin" ? t("studio.video.builtin") : item.name);

  const task = draft.task;
  const having = sourcesFor(sources, task);
  const asked = draft.chosen[task];
  const source: VideoSource | "" = having.some((item) => item.source === asked) && asked ? asked : firstSource(sources, task);
  const place = having.find((item) => item.source === source);
  const choice = place?.tasks.find((item) => item.task === task);
  const template = choice?.templates.find((item) => item.id === draft.template) ?? choice?.templates[0];
  const ownDuration = template?.duration || choice?.duration || 0;
  // A model of the engine has its own lengths.
  const lengths = template && template.durations.length > 0 ? template.durations : (choice?.durations ?? []);
  const durations = [...new Set([...lengths, ...(lengths.length > 0 && ownDuration > 0 ? [ownDuration] : [])])].sort((a, b) => a - b);
  const duration = among(durations, draft.duration, ownDuration, 0);
  const aspects = choice?.aspects ?? [];
  const aspect = among(aspects, draft.aspect, template?.aspect || choice?.aspect || "", "");
  const resolutions = choice?.resolutions ?? [];
  const resolution = among(resolutions, draft.resolution, choice?.resolution ?? "", "");
  const takesNegative = template ? template.negative : (choice?.negative ?? false);
  const takesSeed = choice?.seed ?? false;
  // A continuation lasts while the picture is the frame it was started with.
  const continues = task === "image" && draft.continues && draft.continues.frame === draft.image ? draft.continues : null;
  // The next piece of a storyboard has a text of its own.
  const prompt = continues ? draft.next : draft.prompts[task];
  const setPrompt = (text: string) => set(continues ? { next: text } : { prompts: { ...draft.prompts, [task]: text } });
  const input = task === "image" ? draft.image : task === "clip" ? draft.clip : "";
  const ready = choice !== undefined && choice.missing === "";
  const job = jobId === null ? undefined : jobs.find((item) => item.id === jobId);
  const local = source === "comfy" || source === "builtin";
  // The piece to be made stands at the end of its storyboard while that one is on the screen.
  const pending = continues && board && board.id === continues.id ? { frame: continues.frame, seconds: duration, making: busy } : null;
  // The clips of the tray, with the one made last until the history tells it.
  const tray = withResult(recent.items, record && !recent.gone(record) ? (recent.recordOf(record.id) ?? record) : null);
  const shownFile = show.file;
  // The clip on the player as the history knows it: what is done with a clip of the history is done with it.
  const own = shownFile === "" ? undefined : (recent.itemOf(shownFile) ?? tray.find((item) => item.picture.file === shownFile));
  // The preview shows the clip that is being made.
  const making = busy && (ahead || shownFile === "");
  // The clips the dialog pages through: the tray, and the clip on the player when it is not there.
  const pages = own && !tray.some((item) => item.picture.file === shownFile) ? [own, ...tray] : tray;
  const opened = open === null ? -1 : pages.findIndex((item) => item.picture.file === open);
  const boarded = useMemo(
    () => new Set(boards.flatMap((sequence) => [sequence.built, ...sequence.pieces.map((piece) => piece.file)])),
    [boards],
  );
  // Where the player stands in the storyboard under it: the piece it shows, -1 for a clip of no storyboard.
  const standing = !board ? -1 : show.whole ? show.index : board.pieces.findIndex((piece) => piece.file === shownFile);

  // A clip deleted from the history leaves the player.
  const known = useRef("");
  useEffect(() => {
    if (own) {
      known.current = shownFile;
    } else if (known.current !== "" && known.current === shownFile && !show.whole) {
      known.current = "";
      show.show("");
    }
  });

  /** Puts a clip of the tray on the player, with the storyboard it belongs to under it. */
  const choose = (file: string) => {
    setAhead(false);
    const home =
      board && holds(board, file)
        ? board
        : (boards.find((sequence) => sequence.built === file) ?? boards.find((sequence) => holds(sequence, file)));
    if (home && home.id !== board?.id) {
      setBoard(home);
    }
    if (home && home.fresh && home.built === file) {
      // The joined clip of a storyboard is the whole of it.
      show.showWhole();
    } else {
      show.show(file);
    }
  };

  useTraySwitch(root, (by) => {
    const next = stepped(tray, making ? "" : shownFile, by);
    if (next) {
      choose(next.picture.file);
    }
  });

  /** Asks for another clip with the request a clip was made with. */
  const more = (made: GeneratedRecord) => {
    take(made);
    setAgain((count) => count + 1);
  };

  // The storyboard ends with another frame than the next piece was to start from: the kept part of
  // its last piece was moved, or another piece stands last. The next piece takes the new frame.
  const ending = pending && board && !busy ? board.pieces[board.pieces.length - 1] : undefined;
  const moved = ending && continues && !ending.missing && (ending.file !== continues.from || ending.endMs !== continues.endMs) ? ending : undefined;
  const movedFile = moved?.file ?? "";
  const movedEnd = moved?.endMs ?? 0;
  useEffect(() => {
    if (movedFile === "") {
      return;
    }
    let dropped = false;
    api
      .videoContinue(movedFile)
      .then((found) => {
        if (dropped) {
          return;
        }
        setDraft((current) =>
          current.continues && current.continues.frame === current.image
            ? {
                ...current,
                image: found.frame,
                continues: { ...current.continues, from: movedFile, endMs: movedEnd, frame: found.frame, before: found.prompt },
              }
            : current,
        );
      })
      .catch((error: unknown) => {
        if (dropped) {
          return;
        }
        // Without its frame the piece has nothing to start from: the form goes back to a clip of its own.
        taking.current.showError(error);
        setDraft((current) => ({ ...current, continues: null, image: "" }));
      });
    return () => {
      dropped = true;
    };
  }, [movedFile, movedEnd]);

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
      template: local ? (template?.id ?? "") : "",
    };
    setBusy(true);
    setRecord(null);
    // The next piece of a storyboard is made with the storyboard in sight; any other clip takes the preview.
    setAhead(!continues);
    try {
      if (continues) {
        // The scene and the cuts of the strip as they stand: the piece is asked and joined with them.
        await strip.current?.keep();
      }
      const id = await withCloud((confirmed) => api.videoStart(request, confirmed, continues?.from ?? ""));
      setJobId(id);
      const result = await jobResult<GeneratedRecord>(id);
      setRecord(result);
      const joined = result.pictures[0]?.file ?? "";
      if (continues && joined !== "") {
        // The frame belongs to the clip before this piece: the next one takes its own.
        set({ continues: null, image: "", next: "" });
        // The result is the storyboard joined again: the player stands where the new piece comes in.
        const grown = await api.sequenceOpen(joined);
        setBoard(grown);
        show.showWhole(grown.pieces.length - 1);
      } else {
        show.show(joined);
      }
    } catch (error) {
      showError(error);
    } finally {
      setBusy(false);
      setJobId(null);
      setAhead(false);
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
      case "engine":
        return <LocalVideo />;
      case "kit":
        return place.source === "builtin" ? <LocalVideo /> : <KitSetup id={choice.kit} />;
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
            options={having.map((item) => ({ value: item.source, label: sourceName(item) }))}
            onChange={(next) => set({ chosen: { ...draft.chosen, [task]: next } })}
          />
        </Field>
        {missing()}
        {local && choice.templates.length > 1 ? (
          <Field label={place.source === "builtin" ? t("studio.video.model") : t("studio.video.template")}>
            <Select
              value={template?.id ?? ""}
              options={choice.templates.map((item) => ({ value: item.id, label: item.name }))}
              onChange={(id) => set({ template: id, duration: 0, aspect: "" })}
            />
          </Field>
        ) : null}
        {continues ? (
          <div className="next-piece">
            <img src={previewUrl({ path: continues.frame, modified: 0 }, 512)} alt="" draggable={false} />
            <div className="next-piece-text">
              <div className="next-piece-head">
                <strong>{t("studio.nextPiece.title", { name: continues.name })}</strong>
                <Button small onClick={() => set({ continues: null, image: "", next: "" })}>
                  {t("common.cancel")}
                </Button>
              </div>
              <span>{t("studio.nextPiece.from")}</span>
            </div>
          </div>
        ) : task === "image" ? (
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
        {continues ? (
          <Field label={t("studio.nextPiece.prompt")} hint={t("studio.nextPiece.promptHint")}>
            <div className="next-field" ref={nextField}>
              <EnglishField key="next" value={prompt} onChange={setPrompt} bind={bindPrompt}>
                {({ onBlur }) => (
                  <TextArea value={prompt} onChange={setPrompt} onBlur={onBlur} rows={4} placeholder={t("studio.nextPiece.placeholder")} />
                )}
              </EnglishField>
              {continues.before === "" ? null : (
                <div className="next-before">
                  <span title={continues.before}>{t("studio.nextPiece.before", { text: continues.before })}</span>
                  <Button small onClick={() => setPrompt(continues.before)}>
                    {t("studio.nextPiece.useBefore")}
                  </Button>
                </div>
              )}
            </div>
          </Field>
        ) : (
          <Field label={task === "clip" ? t("studio.video.changePrompt") : t("studio.prompt")}>
            <EnglishField key="own" value={prompt} onChange={setPrompt} bind={bindPrompt}>
              {({ onBlur }) => <TextArea value={prompt} onChange={setPrompt} onBlur={onBlur} rows={4} placeholder={DEFAULT_VIDEO_PROMPT[task]} />}
            </EnglishField>
          </Field>
        )}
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
            {sourceName(place)} · {place.remote ? t("ai.remote") : t("ai.local")}
          </Tag>
          <Button
            variant="primary"
            // A piece whose frame is being taken again waits for it.
            disabled={busy || !ready || movedFile !== "" || prompt.trim() === "" || (task !== "text" && input.trim() === "")}
            onClick={() => void run()}
          >
            {busy ? t("common.working") : t("studio.video.run")}
          </Button>
        </div>
        {job ? <JobRow job={job} /> : null}
        {local ? <p className="tool-text">{t("studio.video.slow")}</p> : null}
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
        <div className="session" ref={root}>
          <RecentTray
            items={tray}
            shown={making || shownFile === "" ? [] : [shownFile]}
            making={busy}
            makingShown={making}
            boarded={boarded}
            onPick={(item) => choose(item.picture.file)}
            onMaking={() => setAhead(true)}
          />
          <div className="session-view">
            {making ? (
              <div className="studio-pending studio-pending-wide">{t("studio.video.pending")}</div>
            ) : shownFile !== "" ? (
              <div className="gallery-item">
                {isClip(shownFile) ? (
                  <ClipPlayer
                    key={shownFile}
                    ref={player}
                    file={shownFile}
                    loop={show.loop}
                    onLength={(seconds) => show.measure(shownFile, seconds)}
                    onTime={show.onTime}
                    onRunning={show.onRunning}
                    onEnded={show.onEnded}
                  />
                ) : (
                  // A template that saves an animated picture: the web view plays it as a picture.
                  <p className="tool-text">{t("studio.video.animated")}</p>
                )}
                {board && (show.whole || standing >= 0) ? (
                  <p className="clip-caption">
                    {!show.whole
                      ? t("studio.board.piece", { number: standing + 1 })
                      : standing >= 0
                        ? t("studio.board.wholeAt", { number: standing + 1, count: board.pieces.length })
                        : t("studio.board.wholeClip")}
                  </p>
                ) : null}
                <div className="gallery-actions">
                  {own && isClip(shownFile) ? (
                    <Button small onClick={() => setOpen(shownFile)}>
                      {t("studio.open")}
                    </Button>
                  ) : null}
                  {own && remade(own.record) ? (
                    <Button small disabled={busy} onClick={() => more(own.record)}>
                      {t("studio.more")}
                    </Button>
                  ) : null}
                  {isClip(shownFile) ? (
                    <>
                      <Button small variant="primary" disabled={busy} onClick={() => void continueFrom(shownFile)}>
                        {t("studio.video.continue")}
                      </Button>
                      <Button small onClick={() => setEnhancing(shownFile)}>
                        {t("studio.enhance.open")}
                      </Button>
                      {board && holds(board, shownFile) ? null : (
                        <Button small onClick={() => void openBoard(shownFile)}>
                          {t("studio.board.title")}
                        </Button>
                      )}
                      <Button small onClick={() => set({ task: "clip", clip: shownFile })}>
                        {t("studio.editThis")}
                      </Button>
                      <Button small onClick={() => void frameToEditor(shownFile, player.current)}>
                        {t("studio.video.frame")}
                      </Button>
                    </>
                  ) : null}
                  <Button small onClick={() => reveal(shownFile)}>
                    {isMac() ? t("common.revealMac") : t("common.reveal")}
                  </Button>
                  <Button small onClick={() => void saveAs(shownFile)}>
                    {t("studio.video.saveAs")}
                  </Button>
                  {own ? (
                    <Button
                      small
                      onClick={() => {
                        void confirm({ title: t("studio.delete"), text: t("studio.deleteText", { count: 1 }), danger: true }).then((agreed) => {
                          if (agreed) {
                            void api.generatedDelete([shownFile]).then(() => show.show("")).catch(showError);
                          }
                        });
                      }}
                    >
                      {t("studio.delete")}
                    </Button>
                  ) : null}
                </div>
              </div>
            ) : (
              <EmptyState title={t("studio.video.emptyTitle")} text={t("studio.video.emptyText")} />
            )}
            {board ? (
              <Storyboard
                key={board.id}
                ref={strip}
                sequence={board}
                playing={shownFile}
                locked={busy}
                player={player}
                show={show}
                pending={pending}
                onPlay={(file) => {
                  setAhead(false);
                  show.show(file);
                }}
                onChanged={setBoard}
                onContinue={(file) => void continueFrom(file)}
                onPending={() => setAsking((count) => count + 1)}
                onBuilt={(built) => {
                  setRecord(built);
                  setAhead(false);
                  show.showWhole();
                }}
                onClose={() => {
                  // The clip on the player stays there without its storyboard.
                  if (show.whole) {
                    show.show(shownFile);
                  }
                  setBoard(null);
                }}
              />
            ) : null}
          </div>
        </div>
      </div>
      {opened >= 0 ? (
        <ClipDialog
          items={pages}
          index={opened}
          onIndex={(index) => setOpen(pages[index]?.picture.file ?? null)}
          onClose={() => setOpen(null)}
          onRepeat={(made) => {
            setOpen(null);
            if (remade(made)) {
              take(made);
            }
          }}
          onVariants={(made) => {
            setOpen(null);
            if (remade(made)) {
              more(made);
            }
          }}
          onEdit={(file) => {
            setOpen(null);
            set({ task: "clip", clip: file });
          }}
          onContinue={(file) => {
            setOpen(null);
            void continueFrom(file);
          }}
          onEnhance={(file) => {
            setOpen(null);
            setEnhancing(file);
          }}
          onStoryboard={(file) => {
            setOpen(null);
            void openBoard(file);
          }}
          onCopy={(text) => void copyText(text).then((copied) => copied && notify(t("common.copied")))}
          onDelete={(files) => {
            void api
              .generatedDelete(files)
              .then(() => {
                setOpen(null);
                if (files.includes(shownFile)) {
                  show.show("");
                }
              })
              .catch(showError);
          }}
          onFavorite={(file, on) => {
            // The history tells the change: the tray and the dialog follow it.
            void api.generatedFavorite(file, on).catch(showError);
          }}
          onTrimmed={(part) => {
            const file = part.pictures[0]?.file ?? "";
            setRecord(part);
            setAhead(false);
            show.show(file);
            setOpen(file === "" ? null : file);
          }}
        />
      ) : null}
      {enhancing === null ? null : (
        <EnhanceDialog
          file={enhancing}
          onClose={() => setEnhancing(null)}
          onDone={(better) => {
            setEnhancing(null);
            setRecord(better);
            setAhead(false);
            show.show(better.pictures[0]?.file ?? "");
          }}
        />
      )}
      <AutoRun token={again} onRun={() => void run()} />
      <AutoRun token={launch} onRun={() => void run()} />
    </div>
  );
}
