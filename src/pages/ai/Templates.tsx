// The library of ComfyUI templates: graphs exported from ComfyUI in the API
// format, each with the fields PixelIt fills before a run.

import { useState } from "react";
import { api } from "../../api";
import { useApp } from "../../app/context";
import { useT } from "../../i18n";
import { BUILTIN_TEMPLATE, FILE_TEMPLATE, settingsTemplate, useTemplates } from "../../lib/templates";
import { TEMPLATE_ROLES } from "../../types";
import type { ComfyTemplate, Generation, TemplateCandidate, TemplateDraft, TemplateRole } from "../../types";
import { Button, Field, Modal, Select, Tag, TextInput } from "../../ui";

/** A field of the file being added; an empty role leaves the field as the file has it. */
interface Row extends Omit<TemplateCandidate, "role"> {
  role: TemplateRole | "";
}

interface Adding {
  path: string;
  name: string;
  output: TemplateDraft["output"];
  rows: Row[];
}

function ImportDialog({
  adding,
  onChange,
  onClose,
  onAdd,
}: {
  adding: Adding;
  onChange: (adding: Adding) => void;
  onClose: () => void;
  onAdd: () => void;
}) {
  const { t, td } = useT();
  const roleOptions = [
    { value: "" as const, label: t("ai.templates.roleNone") },
    ...TEMPLATE_ROLES.map((role) => ({ value: role, label: td(`ai.templates.role.${role}`) })),
  ];
  return (
    <Modal
      title={t("ai.templates.importTitle")}
      onClose={onClose}
      wide
      footer={
        <>
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button variant="primary" onClick={onAdd}>
            {t("ai.templates.importAdd")}
          </Button>
        </>
      }
    >
      <Field label={t("ai.templates.name")}>
        <TextInput value={adding.name} onChange={(name) => onChange({ ...adding, name })} wide />
      </Field>
      <Field label={t("ai.templates.makes")}>
        <Tag>{td(`ai.templates.output.${adding.output}`)}</Tag>
      </Field>
      <p className="tool-text">{adding.rows.length === 0 ? t("ai.templates.noFields") : t("ai.templates.fieldsText")}</p>
      {adding.rows.map((row, index) => (
        <div key={`${row.node}:${row.input}`} className="component">
          <div className="component-main">
            <div className="component-name">
              {row.node === "" ? row.input : `${row.title || row.class} · ${row.input}`}
            </div>
            <div className="component-facts">
              {row.node === "" ? t("ai.templates.mark") : `${row.class} #${row.node}${row.value === "" ? "" : ` · ${row.value}`}`}
            </div>
          </div>
          <Select
            value={row.role}
            options={roleOptions}
            disabled={row.node === ""}
            onChange={(role) =>
              onChange({ ...adding, rows: adding.rows.map((item, at) => (at === index ? { ...item, role } : item)) })
            }
          />
        </div>
      ))}
    </Modal>
  );
}

export function TemplatesField({
  generation,
  onGeneration,
}: {
  generation: Generation;
  onGeneration: (patch: Partial<Generation>) => void;
}) {
  const { t, td } = useT();
  const { confirm, notify, showError } = useApp();
  const templates = useTemplates();
  const [adding, setAdding] = useState<Adding | null>(null);
  const chosen = settingsTemplate(generation);
  // A clip is asked for on the video form, with its own choice of a template.
  const pictures = templates.filter((template) => template.output === "image");

  const pick = async () => {
    const path = await api.pickFile("JSON", ["json"]);
    if (!path) {
      return;
    }
    try {
      const draft = await api.templateInspect(path);
      setAdding({ path, name: draft.name, output: draft.output, rows: draft.candidates });
    } catch (error) {
      showError(error);
    }
  };

  const add = async () => {
    if (!adding) {
      return;
    }
    try {
      const slots = adding.rows.flatMap((row) => (row.role === "" ? [] : [{ role: row.role, node: row.node, input: row.input }]));
      const template = await api.templateImport(adding.path, adding.name, slots);
      setAdding(null);
      notify(t("ai.templates.added", { name: template.name }));
    } catch (error) {
      showError(error);
    }
  };

  const remove = async (template: ComfyTemplate) => {
    if (template.origin === "file") {
      // The file stays where it is; the settings stop pointing at it.
      onGeneration({ comfyWorkflow: "", comfyTemplate: chosen === FILE_TEMPLATE ? "" : generation.comfyTemplate });
      return;
    }
    const agreed = await confirm({
      title: t("ai.templates.removeTitle"),
      text: t("ai.templates.removeText", { name: template.name }),
      confirmLabel: t("common.delete"),
    });
    if (!agreed) {
      return;
    }
    try {
      await api.templateRemove(template.id);
      if (chosen === template.id) {
        onGeneration({ comfyTemplate: "" });
      }
    } catch (error) {
      showError(error);
    }
  };

  return (
    <>
      <Field label={t("ai.templates.default")} hint={t("ai.templates.defaultHint")}>
        <Select
          value={chosen}
          options={[
            { value: BUILTIN_TEMPLATE, label: t("studio.templateBuiltin") },
            ...pictures.map((template) => ({
              value: template.id,
              label: template.origin === "file" ? t("studio.templateFile", { name: template.name }) : template.name,
            })),
            ...(chosen === BUILTIN_TEMPLATE || pictures.some((template) => template.id === chosen)
              ? []
              : [{ value: chosen, label: t("studio.templateGone", { name: chosen }) }]),
          ]}
          onChange={(comfyTemplate) => onGeneration({ comfyTemplate })}
        />
      </Field>
      <Field label={t("ai.templates.title")} hint={t("ai.templates.hint")}>
        <Button small onClick={() => void pick()}>
          {t("ai.templates.add")}
        </Button>
      </Field>
      {templates.map((template) => (
        <div key={template.id} className="component">
          <div className="component-main">
            <div className="component-name">{template.name}</div>
            <div className="component-facts">
              {template.roles.length === 0
                ? t("ai.templates.noFieldsShort")
                : template.roles.map((role) => td(`ai.templates.role.${role}`)).join(", ")}
            </div>
          </div>
          <Tag>{td(`ai.templates.task.${template.task}`)}</Tag>
          {template.origin === "library" ? null : <Tag>{td(`ai.templates.origin.${template.origin}`)}</Tag>}
          <Button small onClick={() => void api.revealPath(template.path).catch(showError)}>
            {t("ai.templates.reveal")}
          </Button>
          <Button small onClick={() => void remove(template)}>
            {template.origin === "file" ? t("ai.templates.forget") : t("common.delete")}
          </Button>
        </div>
      ))}
      {adding ? <ImportDialog adding={adding} onChange={setAdding} onClose={() => setAdding(null)} onAdd={() => void add()} /> : null}
    </>
  );
}
