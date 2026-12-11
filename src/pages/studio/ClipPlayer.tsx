// A clip the studio has made, played from the `pixelit` protocol. The
// player hands out the moment it stands at and the frame it shows, and is
// led from outside: to a moment, to play, to stop.

import { forwardRef, useEffect, useImperativeHandle, useRef } from "react";
import { videoUrl } from "../../api/urls";
import { cx } from "../../ui";

export interface ClipHandle {
  /** The moment the player stands at, in seconds. */
  time: () => number;
  /** The length of the clip in seconds; 0 until the player knows it. */
  length: () => number;
  /** The frame on the screen as a PNG in Base64; `null` when the player has none to give. */
  frame: () => string | null;
  /** Stops at a moment, in seconds, and shows its frame. */
  seek: (seconds: number) => void;
  /** Plays, from a moment in seconds when one is given, else from where the player stands. */
  play: (from?: number) => void;
  pause: () => void;
}

const PNG_PREFIX = "data:image/png;base64,";

/** The moment the still of a clip stands at when no other is asked for, in seconds. */
const FIRST_FRAME = 0.05;

/** The state of a player that knows the length of its clip and can be moved in it. */
const HAS_METADATA = 1;

export const ClipPlayer = forwardRef<
  ClipHandle,
  {
    file: string;
    /** A tile in a list: no controls, the first frame stands for the clip. */
    tile?: boolean;
    /** Fills the dialog instead of taking its own height. */
    fill?: boolean;
    /** The moment the still of a tile stands at, in seconds. */
    at?: number;
    /** Starts again at the end; a player does unless it is told otherwise, a tile never. */
    loop?: boolean;
    /** Tells the length of the clip, in seconds, once the player knows it. */
    onLength?: (seconds: number) => void;
    /** Tells the moment the player stands at, in seconds: every frame while it plays, and after it was moved. */
    onTime?: (seconds: number) => void;
    /** Tells that the player started to play, or stopped. */
    onRunning?: (running: boolean) => void;
    /** The clip was played to its end; a player that starts again never tells it. */
    onEnded?: () => void;
    onClick?: (event: React.MouseEvent) => void;
    onDoubleClick?: () => void;
  }
>(function ClipPlayer({ file, tile = false, fill = false, at = 0, loop = true, onLength, onTime, onRunning, onEnded, onClick, onDoubleClick }, ref) {
  const video = useRef<HTMLVideoElement>(null);
  // What the player was asked for before it knew its clip: done once it does.
  const wanted = useRef<{ at: number | null; play: boolean } | null>(null);
  // The listeners as the last render gave them: a frame that is told later reaches the right one.
  const told = useRef({ onTime, onRunning });
  told.current = { onTime, onRunning };
  const ticking = useRef(0);

  const lead = (moment: number | null, play: boolean) => {
    const player = video.current;
    if (!player) {
      return;
    }
    if (player.readyState < HAS_METADATA) {
      wanted.current = { at: moment, play };
      return;
    }
    if (moment !== null) {
      player.currentTime = Math.max(0, moment);
    }
    if (play) {
      // A web view that refuses to play by itself leaves the player standing.
      void player.play().catch(() => told.current.onRunning?.(false));
    } else {
      player.pause();
    }
  };

  const stopTicking = () => {
    cancelAnimationFrame(ticking.current);
    ticking.current = 0;
  };
  const tick = () => {
    const player = video.current;
    if (!player) {
      ticking.current = 0;
      return;
    }
    told.current.onTime?.(player.currentTime);
    ticking.current = requestAnimationFrame(tick);
  };
  useEffect(() => stopTicking, []);

  useImperativeHandle(
    ref,
    () => ({
      time: () => video.current?.currentTime ?? 0,
      length: () => {
        const length = video.current?.duration ?? 0;
        return Number.isFinite(length) ? length : 0;
      },
      frame: () => {
        const player = video.current;
        if (!player || player.videoWidth === 0 || player.videoHeight === 0) {
          return null;
        }
        const canvas = document.createElement("canvas");
        canvas.width = player.videoWidth;
        canvas.height = player.videoHeight;
        const context = canvas.getContext("2d");
        if (!context) {
          return null;
        }
        try {
          context.drawImage(player, 0, 0);
          const url = canvas.toDataURL("image/png");
          return url.startsWith(PNG_PREFIX) ? url.slice(PNG_PREFIX.length) : null;
        } catch {
          // A web view that does not let the page read the frame back.
          return null;
        }
      },
      seek: (seconds) => {
        if (Number.isFinite(seconds)) {
          lead(seconds, false);
        }
      },
      play: (from) => lead(from !== undefined && Number.isFinite(from) ? from : null, true),
      pause: () => {
        if (wanted.current) {
          wanted.current = { ...wanted.current, play: false };
        }
        video.current?.pause();
      },
    }),
    [],
  );

  return (
    <video
      ref={video}
      className={cx("clip", tile && "clip-tile", fill && "clip-fill")}
      // The first frame stands for the clip until it is played.
      src={`${videoUrl(file)}#t=${Math.max(FIRST_FRAME, at).toFixed(2)}`}
      crossOrigin="anonymous"
      controls={!tile}
      muted={tile}
      loop={!tile && loop}
      playsInline
      preload="metadata"
      onLoadedMetadata={(event) => {
        const length = event.currentTarget.duration;
        if (onLength && Number.isFinite(length) && length > 0) {
          onLength(length);
        }
        const asked = wanted.current;
        if (asked) {
          wanted.current = null;
          lead(asked.at, asked.play);
        }
      }}
      onPlay={
        tile
          ? undefined
          : () => {
              onRunning?.(true);
              if (onTime && ticking.current === 0) {
                ticking.current = requestAnimationFrame(tick);
              }
            }
      }
      onPause={
        tile
          ? undefined
          : (event) => {
              stopTicking();
              onRunning?.(false);
              onTime?.(event.currentTarget.currentTime);
            }
      }
      onSeeked={tile ? undefined : (event) => onTime?.(event.currentTarget.currentTime)}
      onEnded={
        tile
          ? undefined
          : () => {
              stopTicking();
              onEnded?.();
            }
      }
      onClick={onClick}
      onDoubleClick={onDoubleClick}
    />
  );
});
