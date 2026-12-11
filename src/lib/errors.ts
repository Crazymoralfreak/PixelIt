// What an error carries besides its text: a log worth copying and a model
// file the search can find.

import { MODEL_KINDS, type AppError, type ModelKind } from "../types";

/** The whole answer of the server, when the error kept one. */
export function errorLog(error: AppError): string {
  return error.params?.log ?? "";
}

/** The text of an error with its log under it, as it is copied. */
export function errorCopy(text: string, error: AppError): string {
  const log = errorLog(error);
  return log === "" ? text : `${text}\n\n${log}`;
}

export interface MissingModel {
  kind: ModelKind;
  /** The file without its folder and extension: what a catalogue is asked for. */
  name: string;
}

/** The model file an error says is missing, when the search knows its kind. */
export function missingModel(error: AppError): MissingModel | null {
  const kind = MODEL_KINDS.find((item) => item === error.params?.kind);
  const value = error.params?.value ?? "";
  if (kind === undefined || value === "") {
    return null;
  }
  const file = value.split(/[\\/]/).pop() ?? value;
  return { kind, name: file.replace(/\.[A-Za-z0-9]+$/, "") };
}
