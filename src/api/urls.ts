// Addresses of pictures served by the `pixelit` protocol of the core.
// Windows reaches a custom scheme at http://pixelit.localhost.
// macOS reaches it at pixelit://localhost. The core accepts both.

import type { FileEntry } from "../types";

import { isMac } from "../lib/platform";

function origin(): string {
  return isMac() ? "pixelit://localhost" : "http://pixelit.localhost";
}

/** A cached thumbnail. The change time makes a new address for a changed file. */
export function thumbUrl(file: Pick<FileEntry, "path" | "modified">, size: number): string {
  return `${origin()}/thumb?path=${encodeURIComponent(file.path)}&size=${size}&m=${file.modified}`;
}

/** A file reduced for the screen. */
export function previewUrl(file: Pick<FileEntry, "path" | "modified">, size: number, page = 0): string {
  return `${origin()}/preview?path=${encodeURIComponent(file.path)}&size=${size}&page=${page}&m=${file.modified}`;
}

/** The picture of an editor session before any step. */
export function editorBaseUrl(id: number): string {
  return `${origin()}/editor/${id}/base`;
}

/** A render of an editor session; `version` comes from the render call. */
export function editorRenderUrl(id: number, version: number): string {
  return `${origin()}/editor/${id}/render?v=${version}`;
}

/** A clip the studio has made. The player asks for it in parts. */
export function videoUrl(path: string): string {
  return `${origin()}/video?path=${encodeURIComponent(path)}`;
}
