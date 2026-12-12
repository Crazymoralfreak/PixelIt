// What the studio made since the program was opened, as a tray in a row
// under the preview: the latest first, one of them chosen for the preview.
// A file of the history that a form was handed stands in the tray as well.

import { useCallback, useEffect, useMemo, useRef, useState, type RefObject } from "react";
import { api } from "../../api";
import { useAppEvent } from "../../api/events";
import { thumbUrl } from "../../api/urls";
import { useT } from "../../i18n";
import { SESSION_START } from "../../lib/session";
import { isClip } from "../../lib/video";
import type { GeneratedRecord } from "../../types";
import { cx } from "../../ui";
import { ClipPlayer } from "./ClipPlayer";
import type { PictureItem } from "./PictureDialog";

/** What a tray holds: the pictures of the studio, or its clips. */
export type RecentKind = "picture" | "clip";

/** The most items a tray shows; older ones stay in the history. */
const MOST = 48;

/** The side of a thumbnail asked for a tile of the tray, in pixels. */
const THUMB = 160;

/** The room left beside a tile the tray scrolls to, so the frame of the chosen one is whole. */
const EDGE = 3;

export interface Recent {
  /** The items of the tray, the latest first. */
  items: PictureItem[];
  /** A file of the history with its record, whenever it was made. */
  itemOf: (file: string) => PictureItem | undefined;
  /** A record as the history holds it now. */
  recordOf: (id: string) => GeneratedRecord | undefined;
  /** Puts a file of the history into the tray. */
  add: (file: string) => void;
  /** Whether the history, read after the record was made, no longer has it. */
  gone: (record: GeneratedRecord) => boolean;
}

/** The history as the tray of one kind sees it, read again whenever it changes. */
export function useRecent(kind: RecentKind): Recent {
  const [records, setRecords] = useState<GeneratedRecord[]>([]);
  // The moment the list on the screen was asked for.
  const [read, setRead] = useState(0);
  // The files a form was handed, with the moment each one came.
  const [added, setAdded] = useState<Record<string, number>>({});
  const latest = useRef(0);

  const load = useCallback(() => {
    const asked = Date.now();
    api
      .generatedList()
      .then((found) => {
        // An answer that comes after a later one is out of date.
        if (asked < latest.current) {
          return;
        }
        latest.current = asked;
        setRecords(found);
        setRead(asked);
      })
      .catch(() => undefined);
  }, []);
  useEffect(load, [load]);
  useAppEvent("generated:changed", load);

  const items = useMemo(() => {
    const found: { item: PictureItem; moment: number }[] = [];
    for (const record of records) {
      if ((record.kind === "video") !== (kind === "clip")) {
        continue;
      }
      for (const picture of record.pictures) {
        const moment = Math.max(record.created >= SESSION_START ? record.created : 0, added[picture.file] ?? 0);
        if (moment > 0) {
          found.push({ item: { record, picture }, moment });
        }
      }
    }
    return found
      .sort((a, b) => b.moment - a.moment)
      .slice(0, MOST)
      .map((entry) => entry.item);
  }, [records, added, kind]);

  const itemOf = useCallback(
    (file: string) => {
      for (const record of records) {
        const picture = record.pictures.find((item) => item.file === file);
        if (picture) {
          return { record, picture };
        }
      }
      return undefined;
    },
    [records],
  );
  const recordOf = useCallback((id: string) => records.find((record) => record.id === id), [records]);
  const add = useCallback((file: string) => {
    setAdded((current) => ({ ...current, [file]: Date.now() }));
  }, []);
  const gone = useCallback(
    (record: GeneratedRecord) => read > record.created && !records.some((item) => item.id === record.id && item.pictures.length > 0),
    [read, records],
  );

  return useMemo(() => ({ items, itemOf, recordOf, add, gone }), [items, itemOf, recordOf, add, gone]);
}

/**
 * The tray with a result the history has not told yet: its pictures stand
 * first until the list is read again.
 */
export function withResult(items: PictureItem[], record: GeneratedRecord | null): PictureItem[] {
  if (!record) {
    return items;
  }
  const fresh = record.pictures
    .filter((picture) => !items.some((item) => item.picture.file === picture.file))
    .map((picture) => ({ record, picture }));
  return fresh.length === 0 ? items : [...fresh, ...items];
}

/** The item a step from the chosen one leads to; the tray goes round. */
export function stepped(items: PictureItem[], chosen: string, by: number): PictureItem | undefined {
  if (items.length === 0) {
    return undefined;
  }
  const at = items.findIndex((item) => item.picture.file === chosen);
  const next = at < 0 ? (by > 0 ? 0 : items.length - 1) : (at + by + items.length) % items.length;
  return items[next];
}

/**
 * Control with Tab, or with Page Down and Page Up, steps through the tray
 * while its form is on the screen and no dialog is open, as the editor
 * steps through its pictures.
 */
export function useTraySwitch(root: RefObject<HTMLElement | null>, step: (by: number) => void) {
  const latest = useRef(step);
  latest.current = step;
  useEffect(() => {
    const onDown = (event: KeyboardEvent) => {
      if (!event.ctrlKey || (event.code !== "Tab" && event.code !== "PageDown" && event.code !== "PageUp")) {
        return;
      }
      const place = root.current;
      if (!place || place.getClientRects().length === 0 || document.querySelector(".modal-backdrop")) {
        return;
      }
      event.preventDefault();
      latest.current(event.code === "PageUp" || (event.code === "Tab" && event.shiftKey) ? -1 : 1);
    };
    window.addEventListener("keydown", onDown);
    return () => window.removeEventListener("keydown", onDown);
  }, [root]);
}

export function RecentTray({
  items,
  shown,
  making,
  makingShown,
  boarded,
  onPick,
  onMaking,
}: {
  items: PictureItem[];
  /** The files the preview shows. */
  shown: readonly string[];
  /** A result is being made: its tile stands first. */
  making: boolean;
  /** The preview shows what is being made. */
  makingShown: boolean;
  /** The clips that stand in a storyboard. */
  boarded?: ReadonlySet<string>;
  onPick: (item: PictureItem) => void;
  /** Goes back to what is being made. */
  onMaking: () => void;
}) {
  const { t } = useT();
  const tray = useRef<HTMLDivElement>(null);
  const first = shown[0] ?? "";

  // The chosen tile stays in sight when the keys step to it.
  useEffect(() => {
    const tile = tray.current?.querySelector(".tray-item-active");
    const box = tray.current;
    if (!(tile instanceof HTMLElement) || !box) {
      return;
    }
    // The tray alone is scrolled: the page stays where it is.
    if (tile.offsetLeft < box.scrollLeft) {
      box.scrollLeft = tile.offsetLeft - EDGE;
    } else if (tile.offsetLeft + tile.offsetWidth > box.scrollLeft + box.clientWidth) {
      box.scrollLeft = tile.offsetLeft + tile.offsetWidth - box.clientWidth + EDGE;
    }
  }, [first, makingShown]);

  // The wheel moves a tray that is wider than its column along; at its end the page scrolls on.
  const empty = items.length === 0 && !making;
  useEffect(() => {
    const box = tray.current;
    if (!box) {
      return;
    }
    const onWheel = (event: WheelEvent) => {
      if (event.ctrlKey || Math.abs(event.deltaX) > Math.abs(event.deltaY)) {
        return;
      }
      const room = box.scrollWidth - box.clientWidth;
      if (room <= 0 || (event.deltaY < 0 ? box.scrollLeft <= 0 : box.scrollLeft >= room - 1)) {
        return;
      }
      event.preventDefault();
      box.scrollLeft += event.deltaY;
    };
    box.addEventListener("wheel", onWheel, { passive: false });
    return () => box.removeEventListener("wheel", onWheel);
  }, [empty]);

  if (empty) {
    return null;
  }
  const keys = t("studio.recent.keys", { next: "Ctrl+Tab", previous: "Ctrl+Shift+Tab" });
  return (
    <div className="tray session-tray" ref={tray} role="tablist" aria-orientation="horizontal" aria-label={t("studio.recent.label")} title={keys}>
      {making ? (
        <div className={cx("tray-item", makingShown && "tray-item-active")}>
          <button type="button" role="tab" aria-selected={makingShown} className="tray-pick" onClick={onMaking}>
            <span className="session-making">{t("studio.recent.making")}</span>
          </button>
        </div>
      ) : null}
      {items.map((item) => {
        const file = item.picture.file;
        const on = shown.includes(file);
        const prompt = item.record.prompt || item.record.finalPrompt;
        return (
          <div key={file} className={cx("tray-item", on && "tray-item-active")}>
            <button type="button" role="tab" aria-selected={on} className="tray-pick" title={prompt === "" ? undefined : prompt} onClick={() => onPick(item)}>
              {isClip(file) ? <ClipPlayer file={file} tile /> : <img src={thumbUrl({ path: file, modified: 0 }, THUMB)} alt="" draggable={false} />}
            </button>
            {boarded?.has(file) ? (
              <span className="session-mark" title={t("studio.recent.board")} aria-label={t("studio.recent.board")}>
                ▤
              </span>
            ) : null}
          </div>
        );
      })}
    </div>
  );
}
