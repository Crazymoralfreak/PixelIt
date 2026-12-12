// The buttons shared by the results of the studio, its history and the
// large views: the ways to make a picture better, behind one button.

import { useState, type ReactNode } from "react";
import type { ActMenu } from "../../components/ActionBar";
import { useT } from "../../i18n";
import { BrushIcon, EnlargeIcon, SlidersIcon, SparklesIcon } from "../../ui/icons";
import { UpscaleDialog } from "./UpscaleOptions";

export interface Improve {
  /** The list of ways to make the picture better. */
  menu: (file: string, canRefine?: boolean) => ActMenu;
  /** The settings of the upscaler, while they are open. */
  dialog: ReactNode;
}

export function useImprove({
  refining,
  onUpscale,
  onRefine,
}: {
  /** A detail pass is running, so another is not started. */
  refining: boolean;
  onUpscale: (file: string, factor: number) => void;
  onRefine: (file: string) => void;
}): Improve {
  const { t } = useT();
  const [options, setOptions] = useState(false);
  const menu = (file: string, canRefine = true): ActMenu => ({
    id: "improve",
    label: t("studio.improveMenu"),
    icon: <SparklesIcon />,
    items: [
      { id: "quality", label: t("studio.quality"), hint: t("studio.qualityHint"), icon: <SparklesIcon />, onClick: () => onUpscale(file, 1) },
      { id: "upscale2", label: t("studio.upscale2"), icon: <EnlargeIcon />, onClick: () => onUpscale(file, 2) },
      { id: "upscale4", label: t("studio.upscale4"), icon: <EnlargeIcon />, onClick: () => onUpscale(file, 4) },
      {
        id: "refine",
        label: refining ? t("common.working") : t("studio.refine"),
        hint: t("studio.refineHint"),
        icon: <BrushIcon />,
        disabled: refining || !canRefine,
        onClick: () => onRefine(file),
      },
      { id: "options", label: t("studio.upscaleOptions"), icon: <SlidersIcon />, onClick: () => setOptions(true) },
    ],
  });
  return { menu, dialog: options ? <UpscaleDialog onClose={() => setOptions(false)} /> : null };
}
