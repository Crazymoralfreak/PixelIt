// The ComfyUI graph a request runs: the one built into PixelIt or a template
// of the library. Shared by the studio and the steps that draw with ComfyUI.

import { useT } from "../i18n";
import { BUILTIN_TEMPLATE } from "../lib/templates";
import type { ComfyTemplate, TemplateTask } from "../types";
import { Field, Select } from "../ui";

export function TemplatePicker({
  value,
  templates,
  tasks,
  allowDefault,
  onChange,
}: {
  /** A name from the library, `builtin`, or empty for the template of the settings. */
  value: string;
  templates: readonly ComfyTemplate[];
  /** The templates offered are the ones for these tasks. */
  tasks: readonly TemplateTask[];
  /** The step can stay on the template of the settings. */
  allowDefault?: boolean;
  onChange: (id: string, template: ComfyTemplate | undefined) => void;
}) {
  const { t } = useT();
  const offered = templates.filter((template) => tasks.includes(template.task));
  const known = value === "" || value === BUILTIN_TEMPLATE || offered.some((template) => template.id === value);
  const options = [
    ...(allowDefault ? [{ value: "", label: t("studio.templateDefault") }] : []),
    { value: BUILTIN_TEMPLATE, label: t("studio.templateBuiltin") },
    ...offered.map((template) => ({
      value: template.id,
      label: template.origin === "file" ? t("studio.templateFile", { name: template.name }) : template.name,
    })),
    // A template that was removed stays visible until another one is chosen.
    ...(known ? [] : [{ value, label: t("studio.templateGone", { name: value }) }]),
  ];
  return (
    <Field label={t("studio.template")} hint={value !== "" && value !== BUILTIN_TEMPLATE ? t("studio.templateHint") : undefined}>
      <Select
        value={value}
        options={options}
        onChange={(id) =>
          onChange(
            id,
            offered.find((template) => template.id === id),
          )
        }
      />
    </Field>
  );
}
