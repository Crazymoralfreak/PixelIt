// What the player beside a storyboard shows: one clip by itself, or the
// whole storyboard. A storyboard whose joined clip is up to date is played
// as that clip, and the moment of the player is found on the strip with the
// transitions counted. Any other is played as a draft: the player is led
// through the pieces, each within its kept part, one after another.

import { useCallback, useEffect, useRef, useState, type RefObject } from "react";
import type { Sequence, SequencePiece } from "../../types";
import type { ClipHandle } from "./ClipPlayer";

/** Where the kept part of a piece ends, in seconds; `length` is the length of its clip, 0 when unknown. */
export function endOf(piece: SequencePiece, length: number): number {
  if (piece.endMs === 0) {
    return length;
  }
  return length > 0 ? Math.min(piece.endMs / 1000, length) : piece.endMs / 1000;
}

/** How long the kept part of a piece is, in seconds; 0 when the length of its clip is unknown. */
export function keptOf(piece: SequencePiece, length: number): number {
  return Math.max(0, endOf(piece, length) - piece.startMs / 1000);
}

/** The pieces of a storyboard laid out in time, in seconds. */
export interface Timeline {
  /** The kept part of every piece. */
  kept: number[];
  /** Where every piece starts. */
  starts: number[];
  total: number;
}

/**
 * Lays the pieces out in time. With `joined` a transition lies over the end
 * of the piece before it, as in the joined clip; without it the pieces
 * follow one another, as a draft plays them.
 */
export function timelineOf(pieces: readonly SequencePiece[], lengths: Readonly<Record<string, number>>, joined: boolean): Timeline {
  const kept = pieces.map((piece) => keptOf(piece, lengths[piece.file] ?? 0));
  const starts: number[] = [];
  let total = 0;
  pieces.forEach((piece, index) => {
    const mine = kept[index] ?? 0;
    if (joined && index > 0 && piece.transition !== "cut") {
      // A transition takes half of the shorter neighbour at most.
      total -= Math.min(piece.fadeMs / 1000, (kept[index - 1] ?? 0) / 2, mine / 2);
    }
    starts.push(Math.max(0, total));
    total = Math.max(0, total) + mine;
  });
  return { kept, starts, total };
}

/** The piece a moment of the timeline falls into; -1 while the lengths of the clips are unknown. */
function pieceAt(line: Timeline, moment: number): number {
  if (line.total <= 0) {
    return -1;
  }
  let found = -1;
  line.starts.forEach((start, index) => {
    if (found < 0 || start <= moment) {
      found = index;
    }
  });
  return found;
}

/** The first piece from `index` on that has a clip to play; -1 when there is none. */
function playable(pieces: readonly SequencePiece[], index: number): number {
  for (let at = Math.max(0, index); at < pieces.length; at += 1) {
    if (!pieces[at]?.missing) {
      return at;
    }
  }
  return -1;
}

/** A moment this close to the end of a kept part is its end, in seconds. */
const END_REACH = 0.02;
/** The player tells its moment every frame; the screen takes it this often, in milliseconds. */
const TOLD_EVERY = 66;

/** What the player is asked to do once it shows the right clip. */
interface Order {
  /** The piece to stand at the start of. */
  index: number;
  play: boolean;
}

export interface Playback {
  /** The clip the player shows; empty when there is none. */
  file: string;
  /** The player follows the whole storyboard. */
  whole: boolean;
  /** The whole storyboard is played as its joined clip, with the transitions as they are. */
  built: boolean;
  running: boolean;
  /** Where the whole clip stands and how long it is, in seconds. */
  position: number;
  total: number;
  /** The piece under the playhead and the share of it that is behind; -1 outside the whole clip. */
  index: number;
  share: number;
  /** The player starts again at the end: a clip by itself does. */
  loop: boolean;
  /** The lengths of the clips, in seconds, as their players told them. */
  lengths: Readonly<Record<string, number>>;
  measure: (file: string, seconds: number) => void;
  /** Shows one clip by itself. */
  show: (file: string) => void;
  /** Shows the whole storyboard, standing at the start of a piece: of the first one unless another is named. */
  showWhole: (index?: number) => void;
  /** Plays the whole storyboard, or stops it; at its end it starts again. */
  toggle: () => void;
  /** Plays the whole storyboard from the start of a piece. */
  playFrom: (index: number) => void;
  /** What the player tells: its moment, whether it plays, the end of its clip. */
  onTime: (seconds: number) => void;
  onRunning: (running: boolean) => void;
  onEnded: () => void;
}

export function usePlayback(board: Sequence | null, player: RefObject<ClipHandle | null>): Playback {
  // The clip that is shown by itself.
  const [file, setFile] = useState("");
  const [wholeAsked, setWholeAsked] = useState(false);
  // The piece a draft stands at.
  const [cursor, setCursor] = useState(0);
  const [running, setRunning] = useState(false);
  // The moment of the player in its clip, in seconds.
  const [time, setTime] = useState(0);
  const [lengths, setLengths] = useState<Record<string, number>>({});
  const [order, setOrder] = useState<Order | null>(null);
  // An order is on its way to the player: what the player tells meanwhile is about the clip before.
  const settling = useRef(false);
  const toldAt = useRef(0);

  const pieces = board?.pieces ?? [];
  const whole = wholeAsked && board !== null;
  const ready = board !== null && board.fresh && board.built !== "";
  const built = whole && ready;
  const draft = whole && !ready;
  const at = Math.min(cursor, Math.max(0, pieces.length - 1));
  const shown = !whole ? file : built ? (board?.built ?? "") : (pieces[at]?.file ?? "");

  let position = 0;
  let total = 0;
  let index = -1;
  let share = 0;
  if (built) {
    const line = timelineOf(pieces, lengths, true);
    total = lengths[shown] ?? line.total;
    position = total > 0 ? Math.min(time, total) : time;
    index = pieceAt(line, position);
    const start = line.starts[index] ?? 0;
    const span = (line.starts[index + 1] ?? Math.max(total, line.total)) - start;
    share = span > 0 ? Math.min(1, Math.max(0, (position - start) / span)) : 0;
  } else if (draft) {
    const line = timelineOf(pieces, lengths, false);
    const piece = pieces[at];
    const mine = line.kept[at] ?? 0;
    const into = piece ? Math.min(mine, Math.max(0, time - piece.startMs / 1000)) : 0;
    total = line.total;
    position = (line.starts[at] ?? 0) + into;
    index = piece ? at : -1;
    share = mine > 0 ? into / mine : 0;
  }

  // What the listeners of the player read: they are told between renders.
  const now = useRef({ pieces, lengths, at, draft, ready, running });
  now.current = { pieces, lengths, at, draft, ready, running: now.current.running };

  const go = useCallback((to: number, play: boolean) => {
    const state = now.current;
    const index = Math.max(0, to);
    settling.current = true;
    setWholeAsked(true);
    setCursor(index);
    setOrder({ index, play });
    // The playhead stands at the start of the piece at once; the order sets the moment right
    // when the storyboard changed in the same step.
    setTime(state.ready ? (timelineOf(state.pieces, state.lengths, true).starts[index] ?? 0) : (state.pieces[index]?.startMs ?? 0) / 1000);
    if (!play) {
      now.current.running = false;
      setRunning(false);
    }
  }, []);

  // The order reaches the player after the render that put the right clip into it.
  useEffect(() => {
    if (!order) {
      return;
    }
    settling.current = false;
    const handle = player.current;
    if (!whole || !handle) {
      return;
    }
    let moment = 0;
    if (built) {
      moment = timelineOf(pieces, lengths, true).starts[order.index] ?? 0;
    } else {
      const next = playable(pieces, order.index);
      if (next < 0) {
        return;
      }
      if (next !== order.index) {
        // A piece whose clip is gone is passed over.
        go(next, order.play);
        return;
      }
      moment = (pieces[next]?.startMs ?? 0) / 1000;
    }
    setTime(moment);
    if (order.play) {
      handle.play(moment);
    } else {
      handle.seek(moment);
    }
    // Only a new order moves the player: the storyboard it reads is the one of the same render.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [order]);

  // A joined clip that went out of date, or came up to date, changes what the player holds:
  // the whole clip stays at the piece it stood at.
  const seen = useRef({ id: board?.id ?? "", ready, whole });
  useEffect(() => {
    const before = seen.current;
    const id = board?.id ?? "";
    seen.current = { id, ready, whole };
    if (before.id !== id || before.ready === ready || !before.whole || !whole) {
      return;
    }
    // The moment the player still holds is one of the clip it showed before the change.
    const stood = ready ? at : pieceAt(timelineOf(pieces, lengths, true), time);
    go(Math.max(0, Math.min(stood, pieces.length - 1)), false);
    // Only the change itself is acted on, with the storyboard of the same render.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [board?.id, ready, whole]);

  const measure = useCallback((clip: string, seconds: number) => {
    setLengths((current) => (current[clip] === seconds ? current : { ...current, [clip]: seconds }));
  }, []);

  const show = useCallback(
    (clip: string) => {
      // A clip that stays on the player stands still, as one that is put there does.
      player.current?.pause();
      settling.current = false;
      now.current.running = false;
      setWholeAsked(false);
      setOrder(null);
      setFile(clip);
      setRunning(false);
      setTime(0);
    },
    [player],
  );

  const showWhole = useCallback((to = 0) => go(to, false), [go]);
  const playFrom = useCallback((to: number) => go(to, true), [go]);

  const toggle = () => {
    if (!whole) {
      go(0, true);
    } else if (running) {
      // A clip that is still on its way to the player tells nothing when it is stopped.
      now.current.running = false;
      setRunning(false);
      player.current?.pause();
    } else if (total > 0 && position >= total - END_REACH) {
      go(0, true);
    } else {
      player.current?.play();
    }
  };

  /** The draft goes on to its next piece, or stops at the end of the last one. */
  const advance = useCallback(() => {
    const state = now.current;
    const next = playable(state.pieces, state.at + 1);
    if (next < 0) {
      state.running = false;
      setRunning(false);
      player.current?.pause();
      return;
    }
    go(next, true);
  }, [go, player]);

  const onTime = useCallback(
    (seconds: number) => {
      if (settling.current) {
        return;
      }
      const state = now.current;
      if (state.draft && state.running) {
        const piece = state.pieces[state.at];
        const end = piece ? endOf(piece, state.lengths[piece.file] ?? 0) : 0;
        if (end > 0 && seconds >= end - END_REACH) {
          advance();
          return;
        }
      }
      const stamp = performance.now();
      if (!state.running || stamp - toldAt.current >= TOLD_EVERY) {
        toldAt.current = stamp;
        setTime(seconds);
      }
    },
    [advance],
  );

  const onRunning = useCallback((on: boolean) => {
    // A player that stops while an order is on its way is the one of the clip before.
    if (settling.current && !on) {
      return;
    }
    now.current.running = on;
    setRunning(on);
  }, []);

  const onEnded = useCallback(() => {
    if (settling.current) {
      return;
    }
    if (now.current.draft) {
      advance();
    } else {
      now.current.running = false;
      setRunning(false);
    }
  }, [advance]);

  return {
    file: shown,
    whole,
    built,
    running: whole && running,
    position,
    total,
    index: whole ? index : -1,
    share,
    loop: !whole,
    lengths,
    measure,
    show,
    showWhole,
    toggle,
    playFrom,
    onTime,
    onRunning,
    onEnded,
  };
}
