// What can be done with a clip from any place that shows one: the file in
// its folder, a copy under another name, the frame on the screen as a
// picture for the editor.

import { api } from "../../api";
import { useApp } from "../../app/context";
import { useT } from "../../i18n";
import { extensionOf, fileName } from "../../lib/format";
import type { ClipHandle } from "./ClipPlayer";

export function useClipActions() {
  const { t } = useT();
  const { notify, showError, openInEditor } = useApp();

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

  return { reveal, saveAs, frameToEditor };
}
