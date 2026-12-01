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
