// What can be done with a clip from any place that shows one: the file in
// its folder, a copy under another name, the frame on the screen as a
// picture for the editor, and FFmpeg installed for the work that needs it.

import { api, toAppError } from "../../api";
import { useApp } from "../../app/context";
import { useT } from "../../i18n";
import { extensionOf, fileName, formatBytes } from "../../lib/format";
import type { AppError } from "../../types";
import type { ClipHandle } from "./ClipPlayer";

/** The catalogue entry that joins clips and takes frames out of them. */
const FFMPEG = "ffmpeg";

export function useClipActions() {
  const { t } = useT();
  const { ai, notify, showError, openInEditor, confirm, jobResult } = useApp();

  const reveal = (file: string) => {
    void api.revealPath(file).catch(showError);
  };

  const saveAs = async (file: string) => {
    const target = await api.pickSave(fileName(file), t("studio.video.clipFiles"), [extensionOf(file) || "mp4"]);
    if (!target) {
      return;
    }
    try {
      await api.generatedSaveAs(file, target);
      notify(t("studio.saved", { count: 1 }));
    } catch (error) {
      showError(error);
    }
  };

  /** Keeps the frame the player shows as a picture and opens it in the editor. */
  const frameToEditor = async (file: string, player: ClipHandle | null) => {
    const data = player?.frame() ?? null;
    if (data === null) {
      notify(t("studio.video.frameFailed"));
      return;
    }
    try {
      openInEditor(await api.videoFrame(file, data));
    } catch (error) {
      showError(error);
    }
  };

  /**
   * Runs work that needs FFmpeg. When it is not installed, offers to
   * install it and runs the work again; a refusal ends the work silently.
   */
  const withMedia = async <T,>(work: () => Promise<T>): Promise<T> => {
    try {
      return await work();
    } catch (error) {
      if (toAppError(error).code !== "mediaMissing") {
        throw error;
      }
    }
    const bytes = ai?.components.find((item) => item.id === FFMPEG)?.bytes ?? 0;
    const agreed = await confirm({
      title: t("studio.video.mediaTitle"),
      text: t("studio.video.mediaText", { size: formatBytes(bytes) }),
      confirmLabel: t("studio.video.mediaInstall"),
    });
    if (!agreed) {
      const cancelled: AppError = { code: "cancelled" };
      throw cancelled;
    }
    await jobResult(await api.componentInstall(FFMPEG));
    return work();
  };

  return { reveal, saveAs, frameToEditor, withMedia };
}
