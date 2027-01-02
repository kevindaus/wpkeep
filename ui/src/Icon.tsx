import type { ReactNode } from "react";

/** WPKeep's own icons, drawn on a 20 by 20 grid. */
const icons = {
  keep: (
    <>
      <path d="M4 3h2.5v2h2V3h3v2h2V3H16v5l-1.5 1.5V17h-9V9.5L4 8z"/>
      <path d="M8.5 17v-3a1.5 1.5 0 0 1 3 0v3"/>
    </>
  ),
  site: (
    <>
      <rect x="2.5" y="3.5" width="15" height="13" rx="2.5"/>
      <path d="M2.5 7.5h15M5.5 5.5h.01M8 5.5h.01M6 11h4M6 13.5h7"/>
    </>
  ),
  staging: (
    <>
      <path d="M8 3h4M8.5 3v4.5L4.2 14.8A1.5 1.5 0 0 0 5.5 17h9a1.5 1.5 0 0 0 1.3-2.2L11.5 7.5V3M6.5 12h7"/>
    </>
  ),
  development: (
    <>
      <path d="m7 6-4 4 4 4M13 6l4 4-4 4M11 4.5l-2 11"/>
    </>
  ),
  folder: (
    <>
      <path d="M2.5 6A1.5 1.5 0 0 1 4 4.5h3.5l2 2H16A1.5 1.5 0 0 1 17.5 8v6.5A1.5 1.5 0 0 1 16 16H4a1.5 1.5 0 0 1-1.5-1.5z"/>
    </>
  ),
  nofolder: (
    <>
      <path d="M2.5 6A1.5 1.5 0 0 1 4 4.5h3.5l2 2H16A1.5 1.5 0 0 1 17.5 8v6.5A1.5 1.5 0 0 1 16 16H4a1.5 1.5 0 0 1-1.5-1.5zM8 11.3h4"/>
    </>
  ),
  alert: (
    <>
      <path d="M10 3.2 17.5 16h-15zM10 8.2v3.6M10 13.8v.01"/>
    </>
  ),
  tag: (
    <>
      <path d="M3 4.5A1.5 1.5 0 0 1 4.5 3H10l7 7-7 7-7-7zM6.7 6.7v.01"/>
    </>
  ),
  grid: (
    <>
      <rect x="3" y="3" width="5.5" height="5.5" rx="1.5"/>
      <rect x="11.5" y="3" width="5.5" height="5.5" rx="1.5"/>
      <rect x="3" y="11.5" width="5.5" height="5.5" rx="1.5"/>
      <rect x="11.5" y="11.5" width="5.5" height="5.5" rx="1.5"/>
    </>
  ),
  list: (
    <>
      <path d="M3.5 5h.01M3.5 10h.01M3.5 15h.01M7 5h10M7 10h10M7 15h10"/>
    </>
  ),
  sort: (
    <>
      <path d="M6 4v12M3 13l3 3 3-3M11 5h6M11 10h4.5M11 15h2.5"/>
    </>
  ),
  plus: (
    <>
      <path d="M10 4v12M4 10h12"/>
    </>
  ),
  chevron: (
    <>
      <path d="m5.5 8 4.5 4.5L14.5 8"/>
    </>
  ),
  close: (
    <>
      <path d="m5 5 10 10M15 5 5 15"/>
    </>
  ),
  check: (
    <>
      <path d="m4 10.5 4 4 8-9"/>
    </>
  ),
  search: (
    <>
      <circle cx="8.7" cy="8.7" r="5.2"/>
      <path d="m12.6 12.6 4.4 4.4"/>
    </>
  ),
  lock: (
    <>
      <rect x="4" y="9" width="12" height="8" rx="2"/>
      <path d="M6.5 9V6.5a3.5 3.5 0 0 1 7 0V9"/>
    </>
  ),
  key: (
    <>
      <circle cx="6.5" cy="13.5" r="3.5"/>
      <path d="m9 11 7.5-7.5M13 7l2.5 2.5"/>
    </>
  ),
  user: (
    <>
      <circle cx="10" cy="7" r="3.3"/>
      <path d="M3.5 17a6.5 6.5 0 0 1 13 0"/>
    </>
  ),
  server: (
    <>
      <rect x="3" y="3.5" width="14" height="5.5" rx="1.5"/>
      <rect x="3" y="11" width="14" height="5.5" rx="1.5"/>
      <path d="M6 6.2h.01M6 13.7h.01"/>
    </>
  ),
  link: (
    <>
      <path d="M8.5 11.5a3 3 0 0 0 4.3 0l3-3a3 3 0 0 0-4.3-4.3l-1 1M11.5 8.5a3 3 0 0 0-4.3 0l-3 3a3 3 0 0 0 4.3 4.3l1-1"/>
    </>
  ),
  dots: (
    <>
      <path d="M5 10h.01M10 10h.01M15 10h.01"/>
    </>
  ),
  menu: (
    <>
      <path d="M3 5.5h14M3 10h14M3 14.5h14"/>
    </>
  ),
  panel: (
    <>
      <rect x="2.5" y="3.5" width="15" height="13" rx="2"/>
      <path d="M12 3.5v13"/>
    </>
  ),
  refresh: (
    <>
      <path d="M16.5 10a6.5 6.5 0 1 1-2-4.7M16.5 3v3.5H13"/>
    </>
  ),
  core: (
    <>
      <path d="m10 2.5 6.5 3.7v7.6L10 17.5l-6.5-3.7V6.2zM3.5 6.2 10 10l6.5-3.8M10 10v7.5"/>
    </>
  ),
  plug: (
    <>
      <path d="M7 3v4M13 3v4M5 7h10v2.5a5 5 0 0 1-10 0zM10 14.5V18"/>
    </>
  ),
  theme: (
    <>
      <path d="M4 3.5h12V10H4zM10 10v2.5M8.5 12.5h3V17h-3zM8 3.5V6M12 3.5V6"/>
    </>
  ),
  spinner: (
    <>
      <path d="M10 3a7 7 0 1 0 7 7"/>
    </>
  ),
  pencil: (
    <>
      <path d="m4 16 .8-3.3L13.5 4 16 6.5l-8.7 8.7zM11.8 5.8l2.4 2.4"/>
    </>
  ),
  chat: <path d="M4.5 3.5h11A1.5 1.5 0 0 1 17 5v7.5a1.5 1.5 0 0 1-1.5 1.5H9.5L6 17v-3H4.5A1.5 1.5 0 0 1 3 12.5V5a1.5 1.5 0 0 1 1.5-1.5zM6.5 7.3h7M6.5 10.3h4.5" />,
  clock: <path d="M10 2.8a7.2 7.2 0 1 0 0 14.4 7.2 7.2 0 0 0 0-14.4zM10 6v4.2l2.8 1.7" />,
  archive: (
    <>
      <path d="M3 4h14v3.5H3zM4.2 7.5V16h11.6V7.5M8 10.5h4"/>
    </>
  ),
  undo: <path d="M7 4 3.5 7.5 7 11M4 7.5h7.5a4.25 4.25 0 0 1 0 8.5H8" />,
  upload: (
    <>
      <path d="M10 12.5v-9M6.5 6.8 10 3.3l3.5 3.5M4 16.5h12"/>
    </>
  ),
  file: (
    <>
      <path d="M5.5 2.5h6l3.5 3.5v10a1.5 1.5 0 0 1-1.5 1.5h-8A1.5 1.5 0 0 1 4 16V4a1.5 1.5 0 0 1 1.5-1.5zM11.5 2.5V6H15"/>
    </>
  ),
  trash: (
    <>
      <path d="M3.5 5.5h13M8 5.5V3.5h4v2M5 5.5l.8 11h8.4l.8-11M8.3 8.5v5M11.7 8.5v5"/>
    </>
  ),
  download: (
    <>
      <path d="M10 3v9M6.5 8.8 10 12.3l3.5-3.5M4 16.5h12"/>
    </>
  ),
} satisfies Record<string, ReactNode>;

export type IconName = keyof typeof icons;

/** Decoration only: the words beside it, or the button's label, say what it is. */
export function Icon({ name, className = "" }: { name: IconName; className?: string }) {
  return (
    <svg aria-hidden="true" viewBox="0 0 20 20" className={`icon ${className}`}>
      {icons[name]}
    </svg>
  );
}
