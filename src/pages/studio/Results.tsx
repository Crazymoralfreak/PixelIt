// The pictures of the current request, and the tiles that show a generation
// while it is still running.

import { previewUrl } from "../../api/urls";
import { ActionBar, type ActMenu } from "../../components/ActionBar";
import { useT } from "../../i18n";
import { isMac } from "../../lib/platform";
import type { GeneratePreview, GeneratedPicture, GeneratedRecord } from "../../types";
import { BrushIcon, ExpandIcon, FolderIcon, LayersIcon, SimilarIcon, VariantsIcon, WandIcon } from "../../ui/icons";
import { useImprove } from "./acts";
import { madeFrom } from "./format";
import { PictureStage } from "./PictureStage";

/**
 * The longest side asked for a picture that fills the column, and for one of
 * several. A cached thumbnail is 640 pixels at most, which looks soft here.
 */
const FULL = 2048;
const HALF = 1024;

export function Results({
  record,
  previews,
  busy,
  count,
  onOpen,
  onVariants,
  onSimilar,
  onEdit,
  onUpscale,
  refining,
  onRefine,
  onEditor,
  onBatch,
  onReveal,
}: {
  record: GeneratedRecord | null;
  previews: GeneratePreview[];
  busy: boolean;
  count: number;
  onOpen: (index: number) => void;
  onVariants: (record: GeneratedRecord) => void;
  onSimilar: (record: GeneratedRecord, file: string) => void;
  onEdit: (file: string) => void;
  onUpscale: (file: string, factor: number) => void;
  /** A detail pass is running, so another is not started. */
  refining: boolean;
  onRefine: (file: string) => void;
  onEditor: (file: string) => void;
  onBatch: (files: string[]) => void;
  onReveal: (file: string) => void;
}) {
  const improve = useImprove({ refining, onUpscale, onRefine });
  if (!busy && (!record || record.pictures.length === 0)) {
    return null;
  }
  const tiles = busy ? Math.max(count, 1) : (record?.pictures.length ?? 0);
  return (
    <div className={tiles > 1 ? "studio-grid" : "studio-grid studio-grid-one"}>
      {improve.dialog}
      {Array.from({ length: tiles }, (_, index) => {
        const picture = record?.pictures[index];
        const preview = previews.find((item) => item.index === index);
        return (
          <ResultTile
            key={picture?.file ?? `pending-${index}`}
            picture={picture}
            preview={preview}
            pending={busy && !picture}
            alone={tiles === 1}
            before={record ? madeFrom(record) : undefined}
            onOpen={() => onOpen(index)}
            onVariants={() => record && onVariants(record)}
            onSimilar={() => record && picture && onSimilar(record, picture.file)}
            onEdit={() => picture && onEdit(picture.file)}
            improve={picture ? improve.menu(picture.file) : undefined}
            onEditor={() => picture && onEditor(picture.file)}
            onBatch={() => picture && onBatch([picture.file])}
            onReveal={() => picture && onReveal(picture.file)}
          />
        );
      })}
    </div>
  );
}

function ResultTile({
  picture,
  preview,
  pending,
  alone,
  before,
  onOpen,
  onVariants,
  onSimilar,
  onEdit,
  improve,
  onEditor,
  onBatch,
  onReveal,
}: {
  picture: GeneratedPicture | undefined;
  preview: GeneratePreview | undefined;
  pending: boolean;
  /** The only tile is as wide as the column, so it needs more pixels. */
  alone: boolean;
  /** The picture this one was made from, when there is one to compare with. */
  before: string | undefined;
  onOpen: () => void;
  onVariants: () => void;
  onSimilar: () => void;
  onEdit: () => void;
  /** The ways to make the picture better. */
  improve: ActMenu | undefined;
  onEditor: () => void;
  onBatch: () => void;
  onReveal: () => void;
}) {
  const { t } = useT();
  const stepUrl = preview?.image ? `data:image/png;base64,${preview.image}` : "";
  return (
    <div className="gallery-item">
      {picture && alone ? (
        // The only picture takes its own shape, and a change shows what it started from.
        <PictureStage
          file={picture.file}
          before={before}
          side={FULL}
          ratio={picture.width > 0 && picture.height > 0 ? picture.width / picture.height : 1}
          onOpen={onOpen}
        />
      ) : picture ? (
        <img src={previewUrl({ path: picture.file, modified: 0 }, HALF)} alt="" draggable={false} onDoubleClick={onOpen} />
      ) : stepUrl ? (
        <img src={stepUrl} alt="" draggable={false} />
      ) : (
        <div className="studio-pending">{pending ? t("studio.pending", { step: preview?.step ?? 0, steps: preview?.steps ?? 0 }) : ""}</div>
      )}
      {picture ? (
        <div className="gallery-actions">
          <ActionBar
            groups={[
              [{ id: "open", label: t("studio.open"), icon: <ExpandIcon />, onClick: onOpen }],
              [
                { id: "more", label: t("studio.more"), icon: <VariantsIcon />, onClick: onVariants },
                { id: "similar", label: t("studio.similar"), icon: <SimilarIcon />, onClick: onSimilar },
                { id: "change", label: t("studio.editThis"), icon: <WandIcon />, onClick: onEdit },
              ],
              improve ? [improve] : [],
              [
                { id: "editor", label: t("viewer.edit"), icon: <BrushIcon />, onClick: onEditor },
                { id: "batch", label: t("viewer.toBatch"), icon: <LayersIcon />, onClick: onBatch },
                { id: "reveal", label: isMac() ? t("common.revealMac") : t("common.reveal"), icon: <FolderIcon />, onClick: onReveal },
              ],
            ]}
          />
        </div>
      ) : null}
    </div>
  );
}
