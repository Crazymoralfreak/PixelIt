// The storyboard of a longer clip as a strip of time: its pieces in order,
// each as wide as it lasts, the joints between them, and at the end the
// piece the form is about to make. Above the strip the whole clip is
// played, as the joined clip or as a draft, and a playhead runs along the
// pieces. A piece or a joint picked on the strip is changed below it: the
// text and the kept part of a piece, the transition of a joint. The final
// clip is joined from the pieces themselves.

import { Fragment, forwardRef, useEffect, useImperativeHandle, useRef, useState, type RefObject } from "react";
import { api } from "../../api";
import { useAppEvent } from "../../api/events";
import { previewUrl } from "../../api/urls";
import { useApp } from "../../app/context";
import { JobRow } from "../../components/JobsPanel";
import { useT } from "../../i18n";
import { fileName } from "../../lib/format";
import { CLIP_EXTENSIONS, clipClock, isClip } from "../../lib/video";
import type { GeneratedRecord, Sequence, SequencePiece, Transition } from "../../types";
import { Button, Field, NumberInput, Section, Segmented, Select, Tag, TextArea, TextInput, cx } from "../../ui";
import { ClipPlayer, type ClipHandle } from "./ClipPlayer";
import { endOf, keptOf, timelineOf, type Playback } from "./playback";

/** A clip of the history the strip can take. */
interface Offer {
  file: string;
  prompt: string;
}

/** The piece the form is about to make. */
export interface PendingPiece {
  /** The frame it starts from, a PNG file. */
  frame: string;
  /** How long it is asked to be, in seconds; 0 when the source decides. */
  seconds: number;
  /** It is being made now. */
  making: boolean;
}

export interface StoryboardHandle {
  /** Keeps the strip as it stands on the screen; `null` when that failed. */
  keep: () => Promise<Sequence | null>;
}

/** What is picked on the strip: a piece, or the joint a piece comes in by. */
interface Picked {
  kind: "piece" | "joint";
  index: number;
}

const NO_CLIP = "";

/** Characters of a prompt that name a clip in the list. */
const LABEL_LENGTH = 60;

const TRANSITIONS: readonly Transition[] = ["cut", "fade", "black", "slide", "wipe"];

/** The sign of a transition on the strip. */
const JOINT_SIGN: Record<Transition, string> = {
  cut: "│",
  fade: "◐",
  black: "●",
  slide: "⇥",
  wipe: "◧",
};

/** The length a transition starts with, and the bounds of it, in milliseconds. */
const FADE_MS = 500;
const SHORTEST_FADE_MS = 100;
const LONGEST_FADE_MS = 3000;

/** The widest a second gets on the strip and the bounds of that for a piece, in pixels. */
const SECOND_WIDTH = 30;
const NARROWEST = 96;
const WIDEST = 360;
/** The length a piece is drawn with until its own is known, in seconds. */
const UNKNOWN_LENGTH = 5;

/** The shortest part of a piece that can be kept, in seconds. */
const SHORTEST_PART = 0.2;
/** An end this close to the end of the clip is the end of the clip, in seconds. */
const END_SNAP = 0.03;
/** The step of an arrow key on an edge of the kept part, in seconds. */
const EDGE_STEP = 0.05;

function shortened(text: string): string {
  return text.length > LABEL_LENGTH ? `${text.slice(0, LABEL_LENGTH)}…` : text;
}

function pieceOf(file: string, prompt: string): SequencePiece {
  return {
    file,
    prompt,
    startMs: 0,
    endMs: 0,
    after: "",
    afterMs: 0,
    transition: "cut",
    fadeMs: 0,
    stale: false,
    missing: false,
  };
}

/** Seconds with two decimals, as the fields of a cut show them. */
function seconds(ms: number): number {
  return Math.round(ms / 10) / 100;
}

/** The place of a piece on the strip: pieces share its width by their lengths, in seconds, up to the widest a piece gets. */
function placeOf(length: number): { flexGrow: number; maxWidth: number } {
  const drawn = length > 0 ? length : UNKNOWN_LENGTH;
  return { flexGrow: drawn, maxWidth: Math.min(WIDEST, Math.max(NARROWEST, Math.round(drawn * SECOND_WIDTH))) };
}


/** The kept part of a clip as a bar with two edges that are dragged. */
function TrimBar({
  length,
  start,
  end,
  disabled,
  startLabel,
  endLabel,
  onMove,
  onDone,
}: {
  /** The length of the clip, the kept part and its edges, in seconds. */
  length: number;
  start: number;
  end: number;
  disabled: boolean;
  startLabel: string;
  endLabel: string;
  onMove: (edge: "start" | "end", seconds: number) => void;
  /** The edge was let go. */
  onDone: () => void;
}) {
  const track = useRef<HTMLDivElement>(null);
  const share = (value: number) => `${(Math.min(length, Math.max(0, value)) / length) * 100}%`;

  const edge = (which: "start" | "end") => {
    const value = which === "start" ? start : end;
    return (
      <button
        type="button"
        className="trim-edge"
        style={{ left: share(value) }}
        disabled={disabled}
        aria-label={which === "start" ? startLabel : endLabel}
        title={which === "start" ? startLabel : endLabel}
        onPointerDown={(event) => event.currentTarget.setPointerCapture(event.pointerId)}
        onPointerMove={(event) => {
          const box = track.current?.getBoundingClientRect();
          if (!box || box.width === 0 || !event.currentTarget.hasPointerCapture(event.pointerId)) {
            return;
          }
          onMove(which, Math.min(1, Math.max(0, (event.clientX - box.left) / box.width)) * length);
        }}
        onPointerUp={(event) => {
          if (event.currentTarget.hasPointerCapture(event.pointerId)) {
            event.currentTarget.releasePointerCapture(event.pointerId);
            onDone();
          }
        }}
        onKeyDown={(event) => {
          if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") {
            return;
          }
          event.preventDefault();
          onMove(which, value + (event.key === "ArrowLeft" ? -EDGE_STEP : EDGE_STEP));
          onDone();
        }}
      />
    );
  };

  return (
    <div className="trim" ref={track}>
      <div className="trim-kept" style={{ left: share(start), width: share(end - start) }} />
      {edge("start")}
      {edge("end")}
    </div>
  );
}

export const Storyboard = forwardRef<
  StoryboardHandle,
  {
    sequence: Sequence;
    /** The clip the player shows. */
    playing: string;
    /** A clip is being made by the form: the strip waits. */
    locked: boolean;
    /** The player beside the strip: an edge of a kept part moves it, and gives its moment to a cut. */
    player: RefObject<ClipHandle | null>;
    /** What that player shows, one clip or the whole storyboard, and the lengths of the clips. */
    show: Playback;
    /** The piece the form is about to make, shown at the end of the strip. */
    pending: PendingPiece | null;
    onPlay: (file: string) => void;
    onChanged: (sequence: Sequence) => void;
    /** Starts the next piece from the frame this clip ends with. */
    onContinue: (file: string) => void;
    /** The piece to be made was picked: the form shows where its text goes. */
    onPending: () => void;
    /** The pieces were joined into a new clip of the history. */
    onBuilt: (record: GeneratedRecord) => void;
    /** The strip is put away, or its storyboard was removed. */
    onClose: () => void;
  }
>(function Storyboard({ sequence, playing, locked, player, show, pending, onPlay, onChanged, onContinue, onPending, onBuilt, onClose }, ref) {
  const { t, td } = useT();
  const { jobs, jobResult, confirm, notify, showError, withCloud } = useApp();
  const [draft, setDraft] = useState(sequence);
  // The strip as it stands now: what an edge that is let go, or the form, keeps.
  const latest = useRef(sequence);
  // The storyboard as the core last told it: a change from outside differs from it.
  const known = useRef(JSON.stringify(sequence));
  const [picked, setPicked] = useState<Picked | null>(null);
  // The lengths of the clips, in seconds, as their tiles tell them.
  const lengths = show.lengths;
  const [jobId, setJobId] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const [offers, setOffers] = useState<Offer[]>([]);
  // The piece to be made stands at the end of the strip: a long strip is scrolled to it.
  const nextPiece = useRef<HTMLDivElement>(null);
  const awaited = pending?.frame ?? "";
  useEffect(() => {
    if (awaited !== "") {
      nextPiece.current?.scrollIntoView({ block: "nearest", inline: "end" });
    }
  }, [awaited]);

  const edit = (next: Sequence) => {
    latest.current = next;
    setDraft(next);
  };

  useEffect(() => {
    const told = JSON.stringify(sequence);
    if (told !== known.current) {
      known.current = told;
      latest.current = sequence;
      setDraft(sequence);
    }
  }, [sequence]);

  // A clip put on the player from outside the strip is the piece that is changed below it.
  useEffect(() => {
    if (show.whole) {
      return;
    }
    const index = latest.current.pieces.findIndex((piece) => piece.file === playing);
    if (index >= 0) {
      setPicked((current) =>
        current?.kind === "piece" && latest.current.pieces[current.index]?.file === playing ? current : { kind: "piece", index },
      );
    }
  }, [playing, show.whole]);

  const loadOffers = () => {
    api
      .generatedList()
      .then((records) =>
        setOffers(
          records
            .filter((record) => record.kind === "video")
            .flatMap((record) =>
              record.pictures
                .filter((picture) => isClip(picture.file))
                .map((picture) => ({ file: picture.file, prompt: record.prompt })),
            ),
        ),
      )
      .catch(() => setOffers([]));
  };
  useEffect(loadOffers, []);
  useAppEvent("generated:changed", loadOffers);

  const job = jobId === null ? undefined : jobs.find((item) => item.id === jobId);
  const waiting = busy || locked;
  const last = draft.pieces[draft.pieces.length - 1];

  /** What the core tells about a kept storyboard: its id and name, its joined clip, and the state of every joint. */
  const told = (kept: Sequence) => {
    known.current = JSON.stringify(kept);
    const current = latest.current;
    edit(
      current.pieces.length === kept.pieces.length
        ? {
            ...current,
            id: kept.id,
            name: current.name === "" ? kept.name : current.name,
            built: kept.built,
            joined: kept.joined,
            fresh: kept.fresh,
            pieces: current.pieces.map((piece, index) => ({
              ...piece,
              stale: kept.pieces[index]?.stale ?? false,
              missing: kept.pieces[index]?.missing ?? false,
            })),
          }
        : kept,
    );
    onChanged(kept);
  };

  const keep = async (next: Sequence): Promise<Sequence | null> => {
    try {
      const kept = await api.sequenceSave(next);
      told(kept);
      return kept;
    } catch (error) {
      showError(error);
      return null;
    }
  };

  useImperativeHandle(ref, () => ({ keep: () => keep(latest.current) }));

  /** A change of the order, of a cut, of a transition or of the pieces: kept at once. */
  const commit = (next: Sequence) => {
    edit(next);
    void keep(next);
  };

  const setPiece = (index: number, patch: Partial<SequencePiece>): Sequence => ({
    ...latest.current,
    pieces: latest.current.pieces.map((piece, at) => (at === index ? { ...piece, ...patch } : piece)),
  });

  const move = (index: number, by: number) => {
    const pieces = [...draft.pieces];
    const [piece] = pieces.splice(index, 1);
    if (!piece) {
      return;
    }
    pieces.splice(index + by, 0, piece);
    setPicked({ kind: "piece", index: index + by });
    commit({ ...draft, pieces });
  };

  const add = (file: string) => {
    const offer = offers.find((item) => item.file === file);
    commit({ ...draft, pieces: [...draft.pieces, pieceOf(file, offer?.prompt ?? "")] });
  };

  const addFile = async () => {
    const file = await api.pickFile(t("studio.video.clipFiles"), CLIP_EXTENSIONS);
    if (file) {
      add(file);
    }
  };

  const pick = (index: number) => {
    const piece = draft.pieces[index];
    setPicked({ kind: "piece", index });
    if (piece && !piece.missing) {
      onPlay(piece.file);
    }
  };

  /** Moves an edge of the kept part of a piece; the player shows the frame the edge stands at. */
  const trim = (index: number, edge: "start" | "end", moment: number) => {
    const piece = latest.current.pieces[index];
    const length = piece ? (lengths[piece.file] ?? 0) : 0;
    if (!piece || length <= 0) {
      return;
    }
    let shown: number;
    if (edge === "start") {
      shown = Math.min(Math.max(0, moment), Math.max(0, endOf(piece, length) - SHORTEST_PART));
      edit(setPiece(index, { startMs: Math.round(shown * 1000) }));
    } else {
      shown = Math.min(length, Math.max(moment, piece.startMs / 1000 + SHORTEST_PART));
      edit(setPiece(index, { endMs: shown >= length - END_SNAP ? 0 : Math.round(shown * 1000) }));
    }
    if (piece.file === playing) {
      player.current?.seek(shown);
    }
  };

  /** Makes a piece again; `joint` starts it from the frame the piece before ends with now. */
  const regenerate = async (index: number, joint: boolean) => {
    setBusy(true);
    try {
      const kept = await api.sequenceSave(latest.current);
      told(kept);
      const id = await withCloud((confirmed) => api.sequenceRegenerate(kept.id, index, joint, confirmed));
      setJobId(id);
      const made = await jobResult<Sequence>(id);
      known.current = JSON.stringify(made);
      edit(made);
      onChanged(made);
      const file = made.pieces[index]?.file;
      if (file) {
        onPlay(file);
      }
    } catch (error) {
      showError(error);
    } finally {
      setBusy(false);
      setJobId(null);
    }
  };

  const build = async () => {
    setBusy(true);
    try {
      const kept = await api.sequenceSave(latest.current);
      told(kept);
      const id = await api.sequenceBuild(kept.id);
      setJobId(id);
      const made = await jobResult<GeneratedRecord>(id);
      // The storyboard now has a joined clip that is up to date: the player takes it at once.
      const joined = (await api.sequencesList()).find((item) => item.id === kept.id);
      if (joined) {
        told(joined);
      }
      onBuilt(made);
      notify(t("studio.board.built"));
    } catch (error) {
      showError(error);
    } finally {
      setBusy(false);
      setJobId(null);
    }
  };

  const remove = async () => {
    const agreed = await confirm({ title: t("studio.board.remove"), text: t("studio.board.removeText"), danger: true });
    if (!agreed) {
      return;
    }
    try {
      await api.sequenceRemove(draft.id);
      onClose();
    } catch (error) {
      showError(error);
    }
  };

  const free = offers.filter((offer) => offer.file !== draft.built && !draft.pieces.some((piece) => piece.file === offer.file));
  const lengthOf = (piece: SequencePiece) => lengths[piece.file] ?? 0;
  // The pieces as the joined clip has them: a transition lies over the end of the piece before it.
  const { kept, total } = timelineOf(draft.pieces, lengths, true);
  const time = (length: number) => t("studio.video.seconds", { count: length.toFixed(1) });

  // What is picked is changed below the strip. Until something is, it is the piece the player
  // shows by itself; while the whole clip is on the player, nothing.
  const shown = show.whole ? -1 : draft.pieces.findIndex((piece) => piece.file === playing);
  const chosen: Picked | null =
    picked && picked.index < draft.pieces.length && (picked.kind === "piece" || picked.index > 0)
      ? picked
      : shown >= 0
        ? { kind: "piece", index: shown }
        : null;
  const chosenPiece = chosen ? draft.pieces[chosen.index] : undefined;

  const piecePanel = (piece: SequencePiece, index: number) => {
    const length = lengthOf(piece);
    const onScreen = piece.file === playing && !piece.missing;
    const cut = piece.startMs > 0 || piece.endMs > 0;
    return (
      <div className="strip-panel">
        <div className="board-head">
          <strong>{t("studio.board.piece", { number: index + 1 })}</strong>
          {length > 0 ? <Tag>{time(keptOf(piece, length))}</Tag> : null}
          {piece.stale ? <Tag tone="warning">{t("studio.board.stale")}</Tag> : null}
          <span className="strip-spacer" />
          <Button small disabled={piece.missing} onClick={() => show.playFrom(index)}>
            {`\u25B6 ${t("studio.board.fromHere")}`}
          </Button>
          <Button small disabled={waiting || index === 0} title={t("studio.board.earlier")} onClick={() => move(index, -1)}>
            ←
          </Button>
          <Button small disabled={waiting || index === draft.pieces.length - 1} title={t("studio.board.later")} onClick={() => move(index, 1)}>
            →
          </Button>
        </div>
        <TextArea
          value={piece.prompt}
          onChange={(prompt) => edit(setPiece(index, { prompt }))}
          onBlur={() => void keep(latest.current)}
          rows={2}
          placeholder={t("studio.board.piecePrompt")}
          disabled={waiting}
        />
        {length > 0 && !piece.missing ? (
          <TrimBar
            length={length}
            start={piece.startMs / 1000}
            end={endOf(piece, length)}
            disabled={waiting}
            startLabel={t("studio.video.trimStart")}
            endLabel={t("studio.video.trimEnd")}
            onMove={(edge, moment) => trim(index, edge, moment)}
            onDone={() => void keep(latest.current)}
          />
        ) : null}
        <div className="board-cut">
          <span>{t("studio.board.keep")}</span>
          <NumberInput
            value={seconds(piece.startMs)}
            onChange={(value) => commit(setPiece(index, { startMs: Math.round(Math.max(0, value) * 1000) }))}
            min={0}
            step={0.1}
            suffix={t("studio.video.secondsUnit")}
            title={t("studio.video.trimStart")}
            disabled={waiting}
          />
          <span>–</span>
          <NumberInput
            value={seconds(piece.endMs)}
            onChange={(value) => commit(setPiece(index, { endMs: Math.round(Math.max(0, value) * 1000) }))}
            min={0}
            step={0.1}
            suffix={t("studio.video.secondsUnit")}
            title={`${t("studio.video.trimEnd")}. ${t("studio.video.trimToEnd")}`}
            disabled={waiting}
          />
          <Button
            small
            disabled={waiting || !onScreen}
            onClick={() => {
              const moment = player.current?.time() ?? 0;
              trim(index, "start", moment);
              void keep(latest.current);
            }}
          >
            {t("studio.board.startHere")}
          </Button>
          <Button
            small
            disabled={waiting || !onScreen}
            onClick={() => {
              const moment = player.current?.time() ?? 0;
              trim(index, "end", moment);
              void keep(latest.current);
            }}
          >
            {t("studio.board.endHere")}
          </Button>
          {cut ? (
            <Button small disabled={waiting} onClick={() => commit(setPiece(index, { startMs: 0, endMs: 0 }))}>
              {t("studio.board.whole")}
            </Button>
          ) : null}
        </div>
        <p className="tool-text">{t("studio.board.cutHint")}</p>
        <div className="gallery-actions">
          <Button small disabled={waiting} title={t("studio.board.againHint")} onClick={() => void regenerate(index, false)}>
            {t("studio.board.again")}
          </Button>
          {piece.stale ? (
            <Button small variant="primary" disabled={waiting} onClick={() => void regenerate(index, true)}>
              {t("studio.board.rejoin")}
            </Button>
          ) : null}
          <Button
            small
            disabled={waiting}
            onClick={() => {
              setPicked(null);
              commit({ ...draft, pieces: draft.pieces.filter((_, at) => at !== index) });
            }}
          >
            {t("studio.board.drop")}
          </Button>
        </div>
      </div>
    );
  };

  const jointPanel = (piece: SequencePiece, index: number) => (
    <div className="strip-panel">
      <div className="board-head">
        <strong>{t("studio.board.joint", { from: index, to: index + 1 })}</strong>
        {piece.stale ? <Tag tone="warning">{t("studio.board.stale")}</Tag> : null}
      </div>
      <Field label={t("studio.board.transition")} hint={piece.transition === "cut" ? t("studio.board.cutNote") : t("studio.board.fadeHint")}>
        <Segmented
          value={piece.transition}
          options={TRANSITIONS.map((value) => ({ value, label: td(`studio.board.transitions.${value}`) }))}
          onChange={(transition) =>
            commit(setPiece(index, { transition, fadeMs: transition === "cut" ? 0 : piece.fadeMs > 0 ? piece.fadeMs : FADE_MS }))
          }
          disabled={waiting}
        />
      </Field>
      {piece.transition === "cut" ? null : (
        <Field label={t("studio.board.fade")}>
          <NumberInput
            value={seconds(piece.fadeMs)}
            onChange={(value) =>
              commit(setPiece(index, { fadeMs: Math.min(LONGEST_FADE_MS, Math.max(SHORTEST_FADE_MS, Math.round(value * 1000))) }))
            }
            min={SHORTEST_FADE_MS / 1000}
            max={LONGEST_FADE_MS / 1000}
            step={0.1}
            suffix={t("studio.video.secondsUnit")}
            disabled={waiting}
          />
        </Field>
      )}
      {piece.stale ? (
        <>
          <p className="tool-text">{t("studio.board.staleText", { number: index + 1 })}</p>
          <div className="gallery-actions">
            <Button small variant="primary" disabled={waiting} onClick={() => void regenerate(index, true)}>
              {t("studio.board.rejoin")}
            </Button>
          </div>
        </>
      ) : null}
    </div>
  );

  return (
    <Section title={t("studio.board.title")}>
      <Field label={t("studio.board.name")}>
        <TextInput value={draft.name} onChange={(name) => edit({ ...latest.current, name })} onBlur={() => void keep(latest.current)} wide />
      </Field>
      <Field label={t("studio.board.scene")} hint={t("studio.board.sceneHint")}>
        <TextArea value={draft.scene} onChange={(scene) => edit({ ...latest.current, scene })} onBlur={() => void keep(latest.current)} rows={2} />
      </Field>
      <div className="transport">
        <Button small variant={draft.fresh ? "primary" : "default"} disabled={draft.pieces.length === 0} onClick={show.toggle}>
          {show.running ? `\u275A\u275A ${t("studio.board.pause")}` : `\u25B6 ${t("studio.board.wholeClip")}`}
        </Button>
        <span className="transport-time">
          {clipClock(show.whole ? show.position : 0)} / {clipClock(show.whole ? show.total : total)}
        </span>
        <span className="strip-spacer" />
        {draft.fresh ? (
          <Tag tone="ok">{t("studio.board.fresh")}</Tag>
        ) : (
          <>
            <span className="transport-state" title={t("studio.board.draftHint")}>
              {draft.built === "" ? t("studio.board.unbuilt") : t("studio.board.changed")}
            </span>
            <Button small variant="primary" disabled={waiting || draft.pieces.length === 0} onClick={() => void build()}>
              {t("studio.board.build")}
            </Button>
          </>
        )}
      </div>
      <div className="strip">
        {draft.pieces.map((piece, index) => (
          <Fragment key={`${piece.file}-${index}`}>
            {index > 0 ? (
              <button
                type="button"
                className={cx(
                  "strip-joint",
                  piece.transition !== "cut" && "strip-joint-soft",
                  piece.stale && "strip-joint-stale",
                  chosen?.kind === "joint" && chosen.index === index && "strip-picked",
                )}
                title={`${t("studio.board.joint", { from: index, to: index + 1 })}: ${td(`studio.board.transitions.${piece.transition}`)}`}
                onClick={() => setPicked({ kind: "joint", index })}
              >
                {JOINT_SIGN[piece.transition]}
              </button>
            ) : null}
            <div
              className={cx(
                "strip-piece",
                chosen?.kind === "piece" && chosen.index === index && "strip-picked",
                show.index === index && "strip-playing",
              )}
              style={placeOf(kept[index] ?? 0)}
              role="button"
              tabIndex={0}
              onClick={() => pick(index)}
              onKeyDown={(event) => {
                if (event.key === "Enter" || event.key === " ") {
                  event.preventDefault();
                  pick(index);
                }
              }}
            >
              {piece.missing ? (
                <div className="strip-gone">{t("studio.board.missing")}</div>
              ) : (
                <ClipPlayer
                  file={piece.file}
                  tile
                  // The still follows the start that is kept: an edge on its way would load the clip again and again.
                  at={(sequence.pieces[index]?.file === piece.file ? (sequence.pieces[index]?.startMs ?? 0) : piece.startMs) / 1000}
                  onLength={(length) => show.measure(piece.file, length)}
                />
              )}
              {show.index === index ? <span className="strip-head" style={{ left: `${show.share * 100}%` }} aria-hidden="true" /> : null}
              <span className="strip-label">
                <b>{index + 1}</b>
                {(kept[index] ?? 0) > 0 ? ` · ${time(kept[index] ?? 0)}` : ""}
              </span>
            </div>
          </Fragment>
        ))}
        {pending ? (
          <>
            {draft.pieces.length > 0 ? (
              <span className="strip-joint strip-joint-next" aria-hidden="true">
                →
              </span>
            ) : null}
            <div
              ref={nextPiece}
              className={cx("strip-piece", "strip-next", pending.making && "strip-making")}
              style={placeOf(pending.seconds)}
              title={t("studio.board.nextFrom", { number: draft.pieces.length })}
              role="button"
              tabIndex={0}
              onClick={onPending}
              onKeyDown={(event) => {
                if (event.key === "Enter" || event.key === " ") {
                  event.preventDefault();
                  onPending();
                }
              }}
            >
              <img src={previewUrl({ path: pending.frame, modified: 0 }, 512)} alt="" draggable={false} />
              <span className="strip-label">
                <b>{draft.pieces.length + 1}</b>
                {` · ${pending.making ? t("studio.board.making") : t("studio.board.willBe")}`}
                {pending.seconds > 0 ? ` · ${time(pending.seconds)}` : ""}
              </span>
            </div>
          </>
        ) : (
          <button type="button" className="strip-add" disabled={waiting || !last || last.missing} onClick={() => last && onContinue(last.file)}>
            + {t("studio.board.next")}
          </button>
        )}
      </div>
      <p className="strip-total">
        {total > 0 ? t("studio.board.total", { length: time(total), count: draft.pieces.length }) : null}
        {pending && draft.pieces.length > 0 ? ` ${t("studio.board.nextFrom", { number: draft.pieces.length })}` : null}
      </p>
      {chosen && chosenPiece ? (
        chosen.kind === "piece" ? (
          piecePanel(chosenPiece, chosen.index)
        ) : (
          jointPanel(chosenPiece, chosen.index)
        )
      ) : (
        <p className="tool-text">{t("studio.board.pick")}</p>
      )}
      <div className="gallery-actions">
        {free.length > 0 ? (
          <Select
            value={NO_CLIP}
            options={[{ value: NO_CLIP, label: t("studio.board.addFromHistory") }, ...free.map((offer) => ({ value: offer.file, label: shortened(offer.prompt || fileName(offer.file)) }))]}
            onChange={(file) => file !== NO_CLIP && add(file)}
            disabled={waiting}
          />
        ) : null}
        <Button small disabled={waiting} onClick={() => void addFile()}>
          {t("studio.board.addFile")}
        </Button>
        <Button small onClick={onClose}>
          {t("studio.board.hide")}
        </Button>
        <Button small disabled={waiting} onClick={() => void remove()}>
          {t("studio.board.remove")}
        </Button>
      </div>
      {job ? <JobRow job={job} /> : null}
      <p className="tool-text">{t("studio.board.limit")}</p>
    </Section>
  );
});
