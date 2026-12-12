// Clips as the forms see them: the video sources with what each one takes,
// the prompt a task starts with, and how a clip is told from a picture.

import { useCallback, useEffect, useState } from "react";
import { api } from "../api";
import { useAppEvent } from "../api/events";
import type { VideoSource, VideoSourceChoice, VideoTask, VideoTaskChoice } from "../types";
import { extensionOf } from "./format";

export const VIDEO_TASKS: readonly VideoTask[] = ["text", "image", "clip"];

const VIDEO_SOURCES: readonly VideoSource[] = ["builtin", "comfy", "kling", "luma", "runway"];

/**
 * The source a clip was made by, as its record names it; empty for a clip
 * that was cut, joined or made better, which no source can make again.
 */
export function sourceOf(service: string | undefined): VideoSource | "" {
  return VIDEO_SOURCES.find((source) => source === service) ?? "";
}

/**
 * The prompt a task starts with. It is what a video model is told, so it is
 * written in English in every language of the interface; the field keeps
 * whatever the user writes instead.
 */
export const DEFAULT_VIDEO_PROMPT: Record<VideoTask, string> = {
  text: "A cinematic shot with smooth camera motion, natural light and rich detail",
  image: "The picture comes to life: gentle natural motion, a slow smooth camera move",
  clip: "The same scene and the same motion as a watercolor painting",
};

/** Extensions a player shows; an animated picture a template saved is shown as a picture. */
const PLAYED = ["mp4", "webm", "mov", "mkv"];

/** Clips a source can be given to change. */
export const CLIP_EXTENSIONS = ["mp4", "webm", "mov", "mkv"];

/** Whether a generated file is a clip for the player. */
export function isClip(file: string): boolean {
  return PLAYED.includes(extensionOf(file).toLowerCase());
}

/** The video sources, read again when the settings, the keys or the templates change. */
export function useVideoOptions(): { sources: VideoSourceChoice[]; reload: () => void } {
  const [sources, setSources] = useState<VideoSourceChoice[]>([]);
  const reload = useCallback(() => {
    api
      .videoOptions()
      .then(setSources)
      .catch(() => setSources([]));
  }, []);
  useEffect(reload, [reload]);
  useAppEvent("templates:changed", reload);
  useAppEvent("ai:changed", reload);
  return { sources, reload };
}

/** What a source offers for a task; `undefined` when it lacks the task. */
export function taskOf(
  sources: readonly VideoSourceChoice[],
  source: VideoSource | "",
  task: VideoTask,
): VideoTaskChoice | undefined {
  return sources.find((item) => item.source === source)?.tasks.find((item) => item.task === task);
}

/** The sources that have a task, ready ones first in their own order. */
export function sourcesFor(sources: readonly VideoSourceChoice[], task: VideoTask): VideoSourceChoice[] {
  return sources.filter((item) => item.tasks.some((choice) => choice.task === task));
}

/** The first source that is ready for a task, or the first that has it. */
export function firstSource(sources: readonly VideoSourceChoice[], task: VideoTask): VideoSource | "" {
  const having = sourcesFor(sources, task);
  const ready = having.find((item) => item.tasks.some((choice) => choice.task === task && choice.missing === ""));
  return (ready ?? having[0])?.source ?? "";
}

/** A moment of a clip as `m:ss`, as a player shows it. */
export function clipClock(seconds: number): string {
  const whole = Math.max(0, Math.floor(seconds));
  return `${Math.floor(whole / 60)}:${String(whole % 60).padStart(2, "0")}`;
}

/** A moment of a clip as `m:ss.d`. */
export function clipTime(seconds: number): string {
  const whole = Math.max(0, seconds);
  const minutes = Math.floor(whole / 60);
  const rest = whole - minutes * 60;
  return `${minutes}:${rest.toFixed(1).padStart(4, "0")}`;
}
