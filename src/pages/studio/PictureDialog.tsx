// A large view of one generated picture, with the request that made it
// and the things that can be done with it.

import { useEffect } from "react";
import { ActionBar } from "../../components/ActionBar";
import { useT } from "../../i18n";
import { fileName } from "../../lib/format";
import { modelTitle, shownRequest } from "../../lib/generation";
import { isMac } from "../../lib/platform";
import type { GeneratedPicture, GeneratedRecord, Tuning } from "../../types";
import { Modal } from "../../ui";
import {
  BrushIcon,
  CopyIcon,
  DotsIcon,
  DownloadIcon,
  FolderIcon,
  HashIcon,
  LayersIcon,
  NextIcon,
  PreviousIcon,
  RefreshIcon,
  SimilarIcon,
  StarIcon,
  TrashIcon,
  VariantsIcon,
  WandIcon,
} from "../../ui/icons";
import { useImprove } from "./acts";
import { madeFrom } from "./format";
import { PictureStage } from "./PictureStage";

/** The longest side of the picture in the dialog: enough to zoom into the detail. */
const SIDE = 4096;

/** The sampler, the schedule and the VAE as one line. LoRA files and embeddings are part of the prompt. */
function tuningLine(tuning: Tuning): string {
  return [
    [tuning.sampler, tuning.scheduler].filter((part) => part !== "").join(" / "),
    tuning.vae ? `VAE ${modelTitle(tuning.vae)}` : "",
  ]
    .filter((part) => part !== "")
    .join(" · ");
}

export interface PictureItem {
  record: GeneratedRecord;
  picture: GeneratedPicture;
}

export function PictureDialog({
  items,
  index,
  onIndex,
  onClose,
  onRepeat,
  onSeed,
  onVariants,
  onSimilar,
  onEdit,
  onUpscale,
  refining = false,
  onRefine,
  onEditor,
  onBatch,
  onReveal,
  onCopy,
  onSave,
  onDelete,
  onFavorite,
}: {
  items: PictureItem[];
  index: number;
  onIndex: (index: number) => void;
  onClose: () => void;
  onRepeat: (record: GeneratedRecord) => void;
  onSeed: (seed: number) => void;
  onVariants: (record: GeneratedRecord) => void;
  onSimilar: (record: GeneratedRecord, file: string) => void;
  onEdit: (file: string) => void;
  onUpscale: (file: string, factor: number) => void;
  /** A detail pass is running, so another is not started. */
  refining?: boolean;
  onRefine: (file: string) => void;
  onEditor: (file: string) => void;
  onBatch: (files: string[]) => void;
  onReveal: (file: string) => void;
  onCopy: (text: string) => void;
  onSave: (files: string[]) => void;
  onDelete: (files: string[]) => void;
  onFavorite: (file: string, on: boolean) => void;
}) {
  const { t, td } = useT();
  const improve = useImprove({ refining, onUpscale, onRefine });
  const item = items[index];

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      // The arrows move through a list that is open.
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
  const written = record.prompt || record.finalPrompt;
  // What the generator was told to avoid: the styles add to it, so the
  // request alone may show nothing. LoRA files and embeddings are shown in
  // the same words the final-prompt line uses.
  const [prompt, negative] = shownRequest(
    written,
    record.finalNegative || record.negative,
    record.tuning,
    record.provider,
  );
  const tuned = tuningLine(record.tuning);

  return (
    <Modal title={fileName(picture.file)} onClose={onClose} full closeLabel={t("common.close")}>
      <div className="studio-view">
        <PictureStage file={picture.file} before={madeFrom(record)} side={SIDE} zoom />
        <div className="studio-view-side">
          <p>{prompt || t("studio.noPrompt")}</p>
          {negative ? <p className="tool-text">{t("studio.negativeLine", { text: negative })}</p> : null}
          <p className="tool-text">
            {td(`studio.kind.${record.kind}`)}
            {record.model ? ` · ${record.model}` : ""}
            {picture.width > 0 ? ` · ${picture.width}×${picture.height}` : ""}
            {` · ${t("studio.seed")} ${picture.seed}`}
          </p>
          {tuned ? <p className="tool-text">{tuned}</p> : null}
          <p className="tool-text">{t("studio.zoomHint")}</p>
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
                { id: "repeat", label: t("studio.repeat"), icon: <RefreshIcon />, disabled: written === "", onClick: () => onRepeat(record) },
                { id: "more", label: t("studio.more"), icon: <VariantsIcon />, disabled: prompt === "", onClick: () => onVariants(record) },
                {
                  id: "similar",
                  label: t("studio.similar"),
                  icon: <SimilarIcon />,
                  disabled: prompt === "",
                  onClick: () => onSimilar(record, picture.file),
                },
                { id: "change", label: t("studio.editThis"), icon: <WandIcon />, onClick: () => onEdit(picture.file) },
              ],
              [improve.menu(picture.file, prompt !== "")],
              [
                { id: "editor", label: t("viewer.edit"), icon: <BrushIcon />, onClick: () => onEditor(picture.file) },
                { id: "batch", label: t("viewer.toBatch"), icon: <LayersIcon />, onClick: () => onBatch([picture.file]) },
              ],
              [
                {
                  id: "rest",
                  label: t("studio.moreActions"),
                  icon: <DotsIcon />,
                  items: [
                    { id: "seed", label: t("studio.takeSeed"), icon: <HashIcon />, onClick: () => onSeed(picture.seed) },
                    { id: "copy", label: t("studio.copyPrompt"), icon: <CopyIcon />, disabled: prompt === "", onClick: () => onCopy(prompt) },
                    {
                      id: "reveal",
                      label: isMac() ? t("common.revealMac") : t("common.reveal"),
                      icon: <FolderIcon />,
                      onClick: () => onReveal(picture.file),
                    },
                    { id: "save", label: t("studio.saveFolder"), icon: <DownloadIcon />, onClick: () => onSave([picture.file]) },
                  ],
                },
                { id: "delete", label: t("studio.delete"), icon: <TrashIcon />, danger: true, onClick: () => onDelete([picture.file]) },
              ],
            ]}
          />
          {improve.dialog}
        </div>
      </div>
    </Modal>
  );
}
