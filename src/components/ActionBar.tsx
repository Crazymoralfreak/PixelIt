// The things done with one result as a row of compact buttons: an icon
// with its name in a tooltip, the main one with its name beside it, and
// a button that opens a list of related ones. The tooltip and the list are
// placed over the page, inside the window, so a scrolling panel never cuts
// them.

import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { cx } from "../ui";

/** One thing that can be done. */
export interface Act {
  id: string;
  label: string;
  icon: ReactNode;
  onClick: () => void;
  disabled?: boolean;
  /** Shown with its name beside the icon: what the result is most often used for. */
  lead?: boolean;
  danger?: boolean;
  /** A switch that is on. */
  on?: boolean;
  /** More words for the tooltip, under the name. */
  hint?: string;
}

/** Related things behind one button: they open as a list with their names. */
export interface ActMenu {
  id: string;
  label: string;
  icon: ReactNode;
  items: Act[];
}

export type ActEntry = Act | ActMenu;

/** The space kept between a floating box and the edge of the window or its button, in pixels. */
const EDGE = 8;
const GAP = 6;

/** A box placed under a button, or over it when there is no room under, and kept inside the window. */
function Floating({
  anchor,
  className,
  role,
  boxRef,
  children,
}: {
  anchor: DOMRect;
  className: string;
  role: "tooltip" | "menu";
  boxRef?: React.RefObject<HTMLDivElement | null>;
  children: ReactNode;
}) {
  const own = useRef<HTMLDivElement>(null);
  const box = boxRef ?? own;
  const [place, setPlace] = useState<{ left: number; top: number } | null>(null);

  useLayoutEffect(() => {
    const size = box.current?.getBoundingClientRect();
    if (!size) {
      return;
    }
    const centred = anchor.left + anchor.width / 2 - size.width / 2;
    const left = Math.max(EDGE, Math.min(centred, window.innerWidth - size.width - EDGE));
    const under = anchor.bottom + GAP;
    const top = under + size.height > window.innerHeight - EDGE ? Math.max(EDGE, anchor.top - GAP - size.height) : under;
    setPlace({ left, top });
  }, [anchor, box, children]);

  return createPortal(
    <div
      ref={box}
      className={className}
      role={role}
      style={{ left: place?.left ?? 0, top: place?.top ?? 0, visibility: place ? "visible" : "hidden" }}
    >
      {children}
    </div>,
    document.body,
  );
}

function isMenu(entry: ActEntry): entry is ActMenu {
  return "items" in entry;
}

export function ActionBar({ groups, label }: { groups: ActEntry[][]; /** The name of the row for a screen reader. */ label?: string }) {
  const [tip, setTip] = useState<{ label: string; hint?: string; anchor: DOMRect } | null>(null);
  const [menu, setMenu] = useState<{ id: string; anchor: DOMRect } | null>(null);
  const list = useRef<HTMLDivElement>(null);
  const opener = useRef<HTMLElement | null>(null);

  // A tooltip belongs to the place its button had: it leaves when the page moves.
  useEffect(() => {
    if (!tip) {
      return;
    }
    const hide = () => setTip(null);
    window.addEventListener("scroll", hide, true);
    return () => window.removeEventListener("scroll", hide, true);
  }, [tip]);

  // An open list closes on a press outside it, on Escape, and when the page moves or the window changes.
  useEffect(() => {
    if (!menu) {
      return;
    }
    const close = () => setMenu(null);
    const onDown = (event: PointerEvent) => {
      const target = event.target as Node | null;
      if (target && (list.current?.contains(target) || opener.current?.contains(target))) {
        return;
      }
      close();
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        // The list alone closes: a dialog under it stays.
        event.stopPropagation();
        close();
        opener.current?.focus();
      }
    };
    const onScroll = (event: Event) => {
      if (!(event.target instanceof Node) || !list.current?.contains(event.target)) {
        close();
      }
    };
    document.addEventListener("pointerdown", onDown, true);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("scroll", onScroll, true);
    window.addEventListener("resize", close);
    return () => {
      document.removeEventListener("pointerdown", onDown, true);
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("resize", close);
    };
  }, [menu]);

  // The list takes the keys once it is open.
  const opened = menu?.id ?? "";
  useEffect(() => {
    if (opened !== "") {
      list.current?.querySelector<HTMLButtonElement>("button:not(:disabled)")?.focus();
    }
  }, [opened]);

  const show = (entry: { label: string; hint?: string }, button: HTMLElement) =>
    setTip({ label: entry.label, hint: entry.hint, anchor: button.getBoundingClientRect() });

  /** What a button does for its tooltip: it shows under the pointer and for the keyboard, and leaves on a press. */
  const tipOf = (entry: { label: string; hint?: string }) => ({
    onPointerEnter: (event: React.PointerEvent<HTMLButtonElement>) => show(entry, event.currentTarget),
    onPointerLeave: () => setTip(null),
    onPointerDown: () => setTip(null),
    onFocus: (event: React.FocusEvent<HTMLButtonElement>) => {
      if (event.currentTarget.matches(":focus-visible")) {
        show(entry, event.currentTarget);
      }
    },
    onBlur: () => setTip(null),
  });

  const step = (event: React.KeyboardEvent<HTMLDivElement>) => {
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") {
      return;
    }
    event.preventDefault();
    const buttons = [...(list.current?.querySelectorAll<HTMLButtonElement>("button:not(:disabled)") ?? [])];
    const at = buttons.findIndex((button) => button === document.activeElement);
    const next = buttons[(at + (event.key === "ArrowDown" ? 1 : buttons.length - 1)) % Math.max(1, buttons.length)];
    next?.focus();
  };

  const button = (entry: ActEntry) => {
    if (isMenu(entry)) {
      const open = menu?.id === entry.id;
      return (
        <button
          key={entry.id}
          type="button"
          className={cx("btn", "act", "act-menu", open && "act-on")}
          aria-label={entry.label}
          aria-haspopup="menu"
          aria-expanded={open}
          disabled={entry.items.length === 0}
          {...tipOf(entry)}
          onClick={(event) => {
            opener.current = event.currentTarget;
            setTip(null);
            setMenu(open ? null : { id: entry.id, anchor: event.currentTarget.getBoundingClientRect() });
          }}
        >
          {entry.icon}
          <span className="act-caret" aria-hidden="true" />
        </button>
      );
    }
    return (
      <button
        key={entry.id}
        type="button"
        className={cx("btn", "act", entry.lead && "act-lead btn-primary", entry.danger && "act-danger", entry.on && "act-on")}
        aria-label={entry.label}
        aria-pressed={entry.on === undefined ? undefined : entry.on}
        disabled={entry.disabled}
        {...tipOf(entry.lead ? { label: entry.hint ?? "" } : entry)}
        onClick={() => {
          setTip(null);
          entry.onClick();
        }}
      >
        {entry.icon}
        {entry.lead ? <span>{entry.label}</span> : null}
      </button>
    );
  };

  const shown = groups.filter((group) => group.length > 0);
  const openMenu = menu ? shown.flat().find((entry): entry is ActMenu => isMenu(entry) && entry.id === menu.id) : undefined;

  return (
    <div className="acts" role="toolbar" aria-label={label}>
      {shown.map((group) => (
        <div key={group.map((entry) => entry.id).join(" ")} className="acts-group">
          {group.map(button)}
        </div>
      ))}
      {tip && tip.label !== "" && !menu ? (
        <Floating anchor={tip.anchor} className="tip" role="tooltip">
          {tip.label}
          {tip.hint ? <span className="tip-hint">{tip.hint}</span> : null}
        </Floating>
      ) : null}
      {menu && openMenu ? (
        <Floating anchor={menu.anchor} className="act-list" role="menu" boxRef={list}>
          <div onKeyDown={step}>
            {openMenu.items.map((item) => (
              <button
                key={item.id}
                type="button"
                role="menuitem"
                className={cx("act-item", item.danger && "act-item-danger")}
                disabled={item.disabled}
                title={item.hint}
                onClick={() => {
                  setMenu(null);
                  item.onClick();
                }}
              >
                {item.icon}
                <span>{item.label}</span>
              </button>
            ))}
          </div>
        </Floating>
      ) : null}
    </div>
  );
}
