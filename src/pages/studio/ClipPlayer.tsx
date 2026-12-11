// A clip the studio has made, played from the `pixelit` protocol. The
// player hands out the moment it stands at and the frame it shows.

import { forwardRef, useImperativeHandle, useRef } from "react";
import { videoUrl } from "../../api/urls";
import { cx } from "../../ui";

export interface ClipHandle {
  /** The moment the player stands at, in seconds. */
  time: () => number;
  /** The length of the clip in seconds; 0 until the player knows it. */
  length: () => number;
  /** The frame on the screen as a PNG in Base64; `null` when the player has none to give. */
  frame: () => string | null;
}

const PNG_PREFIX = "data:image/png;base64,";

export const ClipPlayer = forwardRef<
  ClipHandle,
  {
    file: string;
    /** A tile in a list: no controls, the first frame stands for the clip. */
    tile?: boolean;
    /** Fills the dialog instead of taking its own height. */
    fill?: boolean;
    onClick?: (event: React.MouseEvent) => void;
    onDoubleClick?: () => void;
  }
>(function ClipPlayer({ file, tile = false, fill = false, onClick, onDoubleClick }, ref) {
  const video = useRef<HTMLVideoElement>(null);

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
    }),
    [],
  );

  return (
    <video
      ref={video}
      className={cx("clip", tile && "clip-tile", fill && "clip-fill")}
      // The first frame stands for the clip until it is played.
      src={`${videoUrl(file)}#t=0.05`}
      crossOrigin="anonymous"
      controls={!tile}
      muted={tile}
      loop={!tile}
      playsInline
      preload="metadata"
      onClick={onClick}
      onDoubleClick={onDoubleClick}
    />
  );
});
