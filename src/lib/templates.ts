// ComfyUI templates as the forms see them: the list of the library, the
// template a request would run, and what a generator does with references.

import { useCallback, useEffect, useState } from "react";
import { api } from "../api";
import { useAppEvent } from "../api/events";
import type { ComfyTemplate, Generation, GenerationProvider, TemplateTask } from "../types";

/** The name of the graph built into PixelIt. */
export const BUILTIN_TEMPLATE = "builtin";
/** The name of the file the old setting points at. */
export const FILE_TEMPLATE = "file";
/** Most reference pictures of one request. */
export const MAX_REFERENCES = 4;

/** The templates of the library, read again when the library changes. */
export function useTemplates(): ComfyTemplate[] {
  const [templates, setTemplates] = useState<ComfyTemplate[]>([]);
  const reload = useCallback(() => {
    api
      .templatesList()
      .then(setTemplates)
      .catch(() => setTemplates([]));
  }, []);
  useEffect(reload, [reload]);
  useAppEvent("templates:changed", reload);
  // The file of the old setting is a template too, and it lives in the settings.
  useAppEvent("ai:changed", reload);
  return templates;
}

/** The name of the template the settings choose. */
export function settingsTemplate(generation: Generation): string {
  if (generation.comfyTemplate !== "") {
    return generation.comfyTemplate;
  }
  return generation.comfyWorkflow.trim() === "" ? BUILTIN_TEMPLATE : FILE_TEMPLATE;
}

/**
 * The template a request for `task` runs; `undefined` is the built-in graph.
 * A template the request names is run as asked. The one of the settings is
 * for one task, and the other tasks run the built-in graph.
 */
export function templateOf(
  templates: readonly ComfyTemplate[],
  generation: Generation,
  asked: string,
  task: TemplateTask,
): ComfyTemplate | undefined {
  if (asked !== "") {
    return templates.find((template) => template.id === asked);
  }
  const chosen = templates.find((template) => template.id === settingsTemplate(generation));
  return chosen && chosen.task === task ? chosen : undefined;
}

/** Whether a generator looks at reference pictures. ComfyUI does with a template that has fields for them. */
export function takesReferences(provider: GenerationProvider, template: ComfyTemplate | undefined): boolean {
  switch (provider) {
    case "comfy":
      return (template?.references ?? 0) > 0;
    case "cloud":
    case "ideogram":
      return true;
    case "none":
    case "forge":
    case "sdCpp":
      return false;
    default: {
      const unreachable: never = provider;
      return unreachable;
    }
  }
}
