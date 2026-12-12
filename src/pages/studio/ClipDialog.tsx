// A large view of one clip, with the request that made it and the things
// that can be done with it: a part of it, a frame of it, another clip, its
// next piece, a sharper or smoother copy.

import { useEffect, useRef, useState } from "react";
import { api } from "../../api";
import { useApp } from "../../app/context";
import { ActionBar } from "../../components/ActionBar";
import { useT } from "../../i18n";
import { fileName } from "../../lib/format";
import { isMac } from "../../lib/platform";
import { clipTime } from "../../lib/video";
import type { GeneratedRecord } from "../../types";
import { Button, Field, Modal, NumberInput } from "../../ui";
import {
  ContinueIcon,
  CopyIcon,
  DotsIcon,
  DownloadIcon,
  FilmIcon,
  FolderIcon,
  NextIcon,
  PictureIcon,
  PreviousIcon,
  RefreshIcon,
  SparklesIcon,
  StarIcon,
  TrashIcon,
  VariantsIcon,
  WandIcon,
} from "../../ui/icons";
import { ClipPlayer, type ClipHandle } from "./ClipPlayer";
import { useClipActions } from "./clips";
import type { PictureItem } from "./PictureDialog";

export function ClipDialog({
  items,
  index,
  onIndex,
  onClose,
  onRepeat,
  onVariants,
  onEdit,
  onContinue,
  onEnhance,
  onStoryboard,
  onCopy,
  onDelete,
  onFavorite,
  onTrimmed,
}: {
  items: PictureItem[];
  index: number;
  onIndex: (index: number) => void;
  onClose: () => void;
  onRepeat: (record: GeneratedRecord) => void;
  onVariants: (record: GeneratedRecord) => void;
  /** Opens the clip as the one to change. */
  onEdit: (file: string) => void;
  /** Starts the next piece of the clip from its last frame. */
  onContinue: (file: string) => void;
  /** Opens the choice of what to make better. */
  onEnhance: (file: string) => void;
  /** Opens the storyboard of the clip. */
  onStoryboard: (file: string) => void;
  onCopy: (text: string) => void;
  onDelete: (files: string[]) => void;
  onFavorite: (file: string, on: boolean) => void;
  /** A part was cut out and kept as a clip of its own. */
  onTrimmed?: (record: GeneratedRecord) => void;
}) {
  const { t, td } = useT();
  const { notify, showError } = useApp();
  const { reveal, saveAs, frameToEditor } = useClipActions();
  const player = useRef<ClipHandle>(null);
  const [start, setStart] = useState(0);
  const [end, setEnd] = useState(0);
  const [cutting, setCutting] = useState(false);
  const item = items[index];
  const file = item?.picture.file ?? "";

  // Another clip starts with the whole of it chosen.
  useEffect(() => {
    setStart(0);
    setEnd(0);
  }, [file]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      // The arrows move the player while it is in use.
      if (event.target instanceof HTMLVideoElement || event.target instanceof HTMLInputElement) {
        return;
      }
      // They move through a list that is open as well.
      if (event.target instanceof Element && event.target.closest(".act-list")) {
        return;
      }
      if (event.key === "ArrowLeft") {
        onIndex((index + items.length - 1) % items.length);
      } else if (event.key === "ArrowRight") {
        onIndex((index + 1) % items.length);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [index, items.length, onIndex]);

  if (!item) {
    return null;
  }
  const { record, picture } = item;
  const prompt = record.prompt || record.finalPrompt;
  const task = record.task ?? "";
  /** How the clip came to be: cut, joined, made better, or made for a task. */
  const origin = () => {
    switch (record.service) {
      case "trim":
        return t("studio.video.part");
      case "join":
        return t("studio.board.joined");
      case "enhance":
        return t("studio.enhance.made");
      case "builtin":
      case "comfy":
      case "kling":
      case "luma":
      case "runway":
      case "":
      case undefined:
        return task === "" ? "" : td(`studio.video.task.${task}`);
      default: {
        const unreachable: never = record.service;
        return unreachable;
      }
    }
  };
  const about = [
    td(`studio.kind.${record.kind}`),
    origin(),
    record.model,
    record.duration ? t("studio.video.seconds", { count: record.duration }) : "",
    picture.width > 0 ? `${picture.width}×${picture.height}` : "",
  ]
    .filter((part) => part !== "")
    .join(" · ");

  const round = (seconds: number) => Math.round(seconds * 10) / 10;
  const whole = start === 0 && end === 0;
  const empty = end !== 0 && end <= start;
  const until = end === 0 ? t("studio.video.toEnd") : clipTime(end);

  const cut = async () => {
    setCutting(true);
    try {
      const made = await api.videoTrim(picture.file, Math.round(start * 1000), Math.round(end * 1000));
      notify(t("studio.video.trimmed"));
      onTrimmed?.(made);
    } catch (error) {
      showError(error);
    } finally {
      setCutting(false);
    }
  };

  return (
    <Modal title={fileName(picture.file)} onClose={onClose} full closeLabel={t("common.close")}>
      <div className="studio-view">
        <div className="clip-stage">
          <ClipPlayer key={picture.file} ref={player} file={picture.file} fill />
        </div>
        <div className="studio-view-side">
          <p>{prompt || t("studio.noPrompt")}</p>
          <p className="tool-text">{about}</p>
          <ActionBar
            groups={[
              [
                {
                  id: "previous",
                  label: t("studio.previous"),
                  icon: <PreviousIcon />,
                  disabled: items.length < 2,
                  onClick: () => onIndex((index + items.length - 1) % items.length),
                },
                {
                  id: "next",
                  label: t("studio.next"),
                  icon: <NextIcon />,
                  disabled: items.length < 2,
                  onClick: () => onIndex((index + 1) % items.length),
                },
              ],
              [
                {
                  id: "favorite",
                  label: picture.favorite ? t("studio.unfavorite") : t("studio.favorite"),
                  icon: <StarIcon filled={picture.favorite} />,
                  on: picture.favorite,
                  onClick: () => onFavorite(picture.file, !picture.favorite),
                },
              ],
              [
                {
                  id: "continue",
                  label: t("studio.video.continue"),
                  icon: <ContinueIcon />,
                  lead: true,
                  onClick: () => onContinue(picture.file),
                },
              ],
              [
                { id: "repeat", label: t("studio.repeat"), icon: <RefreshIcon />, disabled: prompt === "", onClick: () => onRepeat(record) },
                { id: "more", label: t("studio.more"), icon: <VariantsIcon />, disabled: prompt === "", onClick: () => onVariants(record) },
                { id: "change", label: t("studio.editThis"), icon: <WandIcon />, onClick: () => onEdit(picture.file) },
              ],
              [
                { id: "enhance", label: t("studio.enhance.open"), icon: <SparklesIcon />, onClick: () => onEnhance(picture.file) },
                { id: "board", label: t("studio.board.title"), icon: <FilmIcon />, onClick: () => onStoryboard(picture.file) },
                {
                  id: "frame",
                  label: t("studio.video.frame"),
                  icon: <PictureIcon />,
                  onClick: () => void frameToEditor(picture.file, player.current),
                },
              ],
              [
                {
                  id: "rest",
                  label: t("studio.moreActions"),
                  icon: <DotsIcon />,
                  items: [
                    { id: "copy", label: t("studio.copyPrompt"), icon: <CopyIcon />, disabled: prompt === "", onClick: () => onCopy(prompt) },
                    {
                      id: "reveal",
                      label: isMac() ? t("common.revealMac") : t("common.reveal"),
                      icon: <FolderIcon />,
                      onClick: () => reveal(picture.file),
                    },
                    { id: "save", label: t("studio.video.saveAs"), icon: <DownloadIcon />, onClick: () => void saveAs(picture.file) },
                  ],
                },
                { id: "delete", label: t("studio.delete"), icon: <TrashIcon />, danger: true, onClick: () => onDelete([picture.file]) },
              ],
            ]}
          />
          <Field label={t("studio.video.trimStart")}>
            <NumberInput value={start} onChange={(value) => setStart(round(value))} min={0} step={0.1} suffix={t("studio.video.secondsUnit")} wide />
            <Button small onClick={() => setStart(round(player.current?.time() ?? 0))}>
              {t("studio.video.fromPlayer")}
            </Button>
          </Field>
          <Field
            label={t("studio.video.trimEnd")}
            hint={end === 0 ? t("studio.video.trimToEnd") : undefined}
            error={empty ? t("studio.video.trimEmpty") : undefined}
          >
            <NumberInput value={end} onChange={(value) => setEnd(round(value))} min={0} step={0.1} suffix={t("studio.video.secondsUnit")} wide />
            <Button small onClick={() => setEnd(round(player.current?.time() ?? 0))}>
              {t("studio.video.fromPlayer")}
            </Button>
          </Field>
          <div className="studio-view-actions">
            <Button small variant="primary" disabled={cutting || whole || empty} onClick={() => void cut()}>
              {cutting
                ? t("common.working")
                : whole
                  ? t("studio.video.trim")
                  : t("studio.video.trimRange", { from: clipTime(start), to: until })}
            </Button>
          </div>
          <p className="tool-text">{t("studio.video.trimHint")}</p>
        </div>
      </div>
    </Modal>
  );
}
