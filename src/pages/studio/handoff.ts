// A request handed from the history or from a result back to the form.

import type { GeneratedRecord } from "../../types";

export type StudioHandoff =
  | { token: number; kind: "repeat"; record: GeneratedRecord }
  | { token: number; kind: "seed"; seed: number }
  | { token: number; kind: "edit"; path: string }
  | { token: number; kind: "similar"; record: GeneratedRecord; path: string }
  | { token: number; kind: "variants"; record: GeneratedRecord }
  | { token: number; kind: "drop"; path: string }
  /** A clip to make again: the video form takes its request, and `run` starts it. */
  | { token: number; kind: "video"; record: GeneratedRecord; run: boolean }
  /** A clip to change. */
  | { token: number; kind: "clip"; path: string }
  /** A clip to continue: the video form starts its next piece from the last frame. */
  | { token: number; kind: "continue"; path: string }
  /** A clip whose storyboard the video form opens. */
  | { token: number; kind: "storyboard"; path: string };
