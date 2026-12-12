// Small line icons for icon buttons. They take the button's text colour.

import type { ReactNode, SVGProps } from "react";

function Glyph({ children, ...rest }: SVGProps<SVGSVGElement> & { children: ReactNode }) {
  return (
    <svg
      viewBox="0 0 24 24"
      width="16"
      height="16"
      aria-hidden="true"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
      {...rest}
    >
      {children}
    </svg>
  );
}

export function DownloadIcon() {
  return (
    <Glyph>
      <path d="M12 3v12" />
      <path d="m7 11 5 5 5-5" />
      <path d="M5 21h14" />
    </Glyph>
  );
}

export function FolderIcon() {
  return (
    <Glyph>
      <path d="M3 7.5h6l2 2H21v9.5H3z" />
    </Glyph>
  );
}

export function PlayIcon() {
  return (
    <Glyph fill="currentColor" stroke="none">
      <path d="M8 5.2v13.6L19.2 12z" />
    </Glyph>
  );
}

export function StopIcon() {
  return (
    <Glyph fill="currentColor" stroke="none">
      <rect x="7" y="7" width="10" height="10" rx="1.5" />
    </Glyph>
  );
}

export function TrashIcon() {
  return (
    <Glyph>
      <path d="M4 7h16" />
      <path d="M9 7V4.5h6V7" />
      <path d="M7 7l1 13h8l1-13" />
    </Glyph>
  );
}

export function OpenIcon() {
  return (
    <Glyph>
      <path d="M14 5h5v5" />
      <path d="M19 5 10 14" />
      <path d="M10 5H5v14h14v-5" />
    </Glyph>
  );
}

export function RefreshIcon() {
  return (
    <Glyph>
      <path d="M20 12a8 8 0 1 1-2.3-5.7" />
      <path d="M20 4v6h-6" />
    </Glyph>
  );
}

export function CopyIcon() {
  return (
    <Glyph>
      <rect x="8" y="8" width="12" height="12" rx="1.5" />
      <path d="M4 16V5.5A1.5 1.5 0 0 1 5.5 4H16" />
    </Glyph>
  );
}

export function ClearIcon() {
  return (
    <Glyph>
      <path d="M5 5l14 14" />
      <path d="M19 5 5 19" />
    </Glyph>
  );
}

export function BrushIcon() {
  return (
    <Glyph>
      <path d="M14.5 4.5 19 9l-8.5 8.5-5.2 1.2 1.2-5.2z" />
      <path d="M13 6l5 5" />
    </Glyph>
  );
}

export function FileIcon() {
  return (
    <Glyph>
      <path d="M7 3.5h7l5 5V20.5H7z" />
      <path d="M14 3.5V9h5" />
    </Glyph>
  );
}

export function LayersIcon() {
  return (
    <Glyph>
      <path d="m12 3 9 5-9 5-9-5z" />
      <path d="m3 12 9 5 9-5" />
    </Glyph>
  );
}

/** A star; filled for a thing that is marked. */
export function StarIcon({ filled = false }: { filled?: boolean }) {
  return (
    <Glyph fill={filled ? "currentColor" : "none"}>
      <path d="m12 3.5 2.6 5.4 5.9.8-4.3 4.1 1 5.8-5.2-2.7-5.2 2.7 1-5.8-4.3-4.1 5.9-.8z" />
    </Glyph>
  );
}

/** One folder up. */
export function UpIcon() {
  return (
    <Glyph>
      <path d="M12 19V6" />
      <path d="m7 11 5-5 5 5" />
    </Glyph>
  );
}

export function PreviousIcon() {
  return (
    <Glyph>
      <path d="m14.5 6-6 6 6 6" />
    </Glyph>
  );
}

export function NextIcon() {
  return (
    <Glyph>
      <path d="m9.5 6 6 6-6 6" />
    </Glyph>
  );
}

/** A view that takes the window. */
export function ExpandIcon() {
  return (
    <Glyph>
      <path d="M4 9V4h5" />
      <path d="M20 9V4h-5" />
      <path d="M4 15v5h5" />
      <path d="M20 15v5h-5" />
    </Glyph>
  );
}

/** One more of the same request. */
export function VariantsIcon() {
  return (
    <Glyph>
      <rect x="4" y="8" width="12" height="12" rx="1.5" />
      <path d="M8 4.5h10.5A1.5 1.5 0 0 1 20 6v10.5" />
      <path d="M10 11v6" />
      <path d="M7 14h6" />
    </Glyph>
  );
}

/** A result close to this one. */
export function SimilarIcon() {
  return (
    <Glyph>
      <path d="M4 9.5c2.7-2.6 5.3-2.6 8 0s5.3 2.6 8 0" />
      <path d="M4 15.5c2.7-2.6 5.3-2.6 8 0s5.3 2.6 8 0" />
    </Glyph>
  );
}

/** A change by a prompt. */
export function WandIcon() {
  return (
    <Glyph>
      <path d="m4 20 10.5-10.5" />
      <path d="m13 8 3 3" />
      <path d="M18 3v4" />
      <path d="M16 5h4" />
      <path d="M7 4v2.5" />
      <path d="M5.75 5.25h2.5" />
      <path d="M19 13v2.5" />
      <path d="M17.75 14.25h2.5" />
    </Glyph>
  );
}

/** A better copy: sharper, larger, with more detail. */
export function SparklesIcon() {
  return (
    <Glyph>
      <path d="m10.5 4 1.8 4.7 4.7 1.8-4.7 1.8-1.8 4.7-1.8-4.7L4 10.5l4.7-1.8z" />
      <path d="m18 15 .8 2.2 2.2.8-2.2.8L18 21l-.8-2.2L15 18l2.2-.8z" />
    </Glyph>
  );
}

export function EnlargeIcon() {
  return (
    <Glyph>
      <path d="M14 4h6v6" />
      <path d="m20 4-7 7" />
      <path d="M10 20H4v-6" />
      <path d="m4 20 7-7" />
    </Glyph>
  );
}

export function SlidersIcon() {
  return (
    <Glyph>
      <path d="M4 7h9" />
      <path d="M17 7h3" />
      <circle cx="15" cy="7" r="2" />
      <path d="M4 17h3" />
      <path d="M11 17h9" />
      <circle cx="9" cy="17" r="2" />
    </Glyph>
  );
}

/** A number: the seed of a picture. */
export function HashIcon() {
  return (
    <Glyph>
      <path d="M9.5 4 7.5 20" />
      <path d="m16.5 4-2 16" />
      <path d="M4.5 9h16" />
      <path d="M3.5 15h16" />
    </Glyph>
  );
}

/** A strip of film: a storyboard. */
export function FilmIcon() {
  return (
    <Glyph>
      <rect x="3" y="5" width="18" height="14" rx="1.5" />
      <path d="M7.5 5v14" />
      <path d="M16.5 5v14" />
      <path d="M3 12h4.5" />
      <path d="M16.5 12H21" />
    </Glyph>
  );
}

/** The next piece after the end of a clip. */
export function ContinueIcon() {
  return (
    <Glyph>
      <path d="M4 5v14" />
      <path d="M8 12h12" />
      <path d="m15 7 5 5-5 5" />
    </Glyph>
  );
}

/** One picture: a frame of a clip. */
export function PictureIcon() {
  return (
    <Glyph>
      <rect x="3.5" y="5" width="17" height="14" rx="1.5" />
      <circle cx="9" cy="10" r="1.5" />
      <path d="m4 17.5 5-4.5 3.5 3 3-2.5 4.5 4" />
    </Glyph>
  );
}

/** More things to do, behind one button. */
export function DotsIcon() {
  return (
    <Glyph fill="currentColor" stroke="none">
      <circle cx="6" cy="12" r="1.7" />
      <circle cx="12" cy="12" r="1.7" />
      <circle cx="18" cy="12" r="1.7" />
    </Glyph>
  );
}
