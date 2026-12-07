/**
 * One stroke mark per section.
 *
 * These are paths, not images: they inherit the nav's text colour, stay sharp
 * at any DPI, and cannot drift out of sync with the label they sit next to.
 * The old pixel-art map chose pictures by dominant colour, which is why the
 * rail had a bottle on Traffic and a spoon on Sessions.
 */

export const SECTION_ICON: Record<string, string[]> = {
  overview: [
    "M4 4h6v6H4z",
    "M14 4h6v6h-6z",
    "M4 14h6v6H4z",
    "M14 14h6v6h-6z",
  ],
  chat: [
    "M4 5.5A1.5 1.5 0 0 1 5.5 4h13A1.5 1.5 0 0 1 20 5.5v9a1.5 1.5 0 0 1-1.5 1.5H10l-4.5 4v-4H5.5A1.5 1.5 0 0 1 4 14.5v-9Z",
    "M8 8.5h8",
    "M8 11.5h5",
  ],
  models: [
    "M12 3 3 7.5l9 4.5 9-4.5L12 3Z",
    "m3 12 9 4.5 9-4.5",
  ],
  keys: [
    "M11.5 12a3.5 3.5 0 1 1-7 0 3.5 3.5 0 1 1 7 0Z",
    "M11.5 12H21",
    "M17.5 12v3",
    "M21 12v2.5",
  ],
  traffic: ["M3 12h4l2.5-6.5 5 13 2.5-6.5H21"],
  sessions: [
    "M5 4h14a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1h-8l-4 4v-4H5a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1Z",
  ],
  settings: [
    "M4 7h8",
    "M17 7h3",
    "M4 17h3",
    "M12 17h8",
    "M17 7a2 2 0 1 1-4 0 2 2 0 1 1 4 0Z",
    "M10 17a2 2 0 1 1-4 0 2 2 0 1 1 4 0Z",
  ],
};
