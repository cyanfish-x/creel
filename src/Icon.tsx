// 与 prototype/index.html 共用图形路径。

const paths: Record<string, string> = {
  git: "M6 3v12m0 0a3 3 0 1 0 .01 0M18 3a3 3 0 1 0 .01 0M18 9q0 9-9 9",
  minus: "M5 12h14",
  refresh: "M20 11a8 8 0 0 0-14-4L3 10m0-6v6h6M4 13a8 8 0 0 0 14 4l3-3m0 6v-6h-6",
  history: "M3 11a9 9 0 1 1 2 7M3 5v6h6m3-4v5l3 2",
  undo: "M9 5l-6 6 6 6M3 11h11q7 0 7 8",
  trash: "M3 6h18M9 6V3h6v3M6 6l1 15h10l1-15M10 10v7m4-7v7",
  plus: "M12 5v14M5 12h14",
  panel: "M4 4h16q2 0 2 2v12q0 2-2 2H4q-2 0-2-2V6q0-2 2-2M9 4v16",
  search: "M17 10a7 7 0 1 1-14 0 7 7 0 1 1 14 0M15 15l6 6",
  folder: "M2 7V5q0-1 2-1h6l2 3h8q2 0 2 2v9q0 2-2 2H4q-2 0-2-2Z",
  down: "M6 9l6 6 6-6",
  right: "M9 6l6 6-6 6",
  up: "M12 20V4m-7 7 7-7 7 7",
  screen: "M2 4h20v13H2zM12 17v4m-5 0h10",
  file: "M5 2h9l5 5v15H5zM14 2v6h5M9 12h6m-6 4h6",
  diff: "M12 4v16M5 9h4M7 7v4M15 15h4M4 4h16q1 0 1 1v14q0 1-1 1H4q-1 0-1-1V5q0-1 1-1Z",
  term: "M3 4h18v16H3zM7 9l3 3-3 3m6 0h4",
  check: "M4 12l5 5L20 6",
  copy: "M9 9h12v12H9zM15 6V3H3v12h3",
  stop: "M7 7h10v10H7z",
  maximize:
    "M4 9V6a2 2 0 0 1 2-2h3M15 4h3a2 2 0 0 1 2 2v3M20 15v3a2 2 0 0 1-2 2h-3M9 20H6a2 2 0 0 1-2-2v-3",
  restore:
    "M9 4v3a2 2 0 0 1-2 2H4M20 9h-3a2 2 0 0 1-2-2V4M15 20v-3a2 2 0 0 1 2-2h3M4 15h3a2 2 0 0 1 2 2v3",
  x: "M6 6l12 12M18 6L6 18",
  list: "M4 6h16M4 12h16M4 18h10",
  sliders: "M4 7h9m4 0h3M15 5v4M4 12h3m4 0h9M9 10v4M4 17h11m4 0h1M17 15v4",
  more: "M12 5a1 1 0 1 0 .01 0M12 12a1 1 0 1 0 .01 0M12 19a1 1 0 1 0 .01 0",
  pin: "M12 17v5M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1z",
  external: "M14 4h6v6M20 4l-9 9M10 6H6a2 2 0 0 0-2 2v10a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2v-4",
  settings:
    "M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6ZM19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33h.09a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82v.09a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1Z",
  shield: "M12 3l7 3v6c0 4.5-3 7.8-7 9-4-1.2-7-4.5-7-9V6l7-3Z",
  info: "M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20ZM12 16v-4M12 8h.01",
  alert:
    "M10.29 3.86 1.82 18a2 2 0 0 0 1.71 3h16.94a2 2 0 0 0 1.71-3L13.71 3.86a2 2 0 0 0-3.42 0ZM12 9v4M12 17h.01",
  chat: "M21 15a2 2 0 0 1-2 2H8l-4 4V5a2 2 0 0 1 2-2h13a2 2 0 0 1 2 2Z",
  clock: "M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20ZM12 6v6l4 2",
  chart: "M4 20h16M7 16v-5M12 16V7M17 16v-8",
  overview: "M5 4h14q2 0 2 2v12q0 2-2 2H5q-2 0-2-2V6q0-2 2-2ZM7.5 9h9M7.5 13h9M7.5 17h5",
  think: "M9 18h6M10 22h4M12 2a7 7 0 0 0-4 12.7c.6.5 1 1.2 1 2v.3h6v-.3c0-.8.4-1.5 1-2A7 7 0 0 0 12 2Z",
  subagent: "M6 4v10a4 4 0 0 0 4 4h4M6 7a2.5 2.5 0 1 0 .01 0M16 18a2.5 2.5 0 1 0 .01 0M14 9h4M16 7v4",
};
paths.agy =
  "M12 0C13.5 8 16 10.5 24 12 16 13.5 13.5 16 12 24 10.5 16 8 13.5 0 12 8 10.5 10.5 8 12 0";
paths.moon = "M20.5 14A9 9 0 0 1 10 3.5 9 9 0 1 0 20.5 14Z";
paths.sun =
  "M17 12a5 5 0 1 1-10 0 5 5 0 1 1 10 0M12 1v2m0 18v2M1 12h2m18 0h2M4 4l1.5 1.5m13 13L20 20M4 20l1.5-1.5m13-13L20 4";
export function Icon({ name }: { name: string }) {
  return (
    <svg
      aria-hidden="true"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.7"
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      {name === "codex" ? (
        Array.from({ length: 6 }, (_, n) => (
          <path
            key={n}
            transform={`rotate(${n * 60} 12 12)`}
            d="M8 14.3V6.9a5 5 0 0 1 9.4-2.4L18 5.7M8 9.7l4-2.3"
          />
        ))
      ) : name === "panelOpen" ? (
        <>
          <path d={paths.panel} />
          <path
            d="M4 4h5v16H4q-2 0-2-2V6q0-2 2-2Z"
            fill="currentColor"
            stroke="none"
          />
        </>
      ) : (
        <path
          d={paths[name]}
          {...(name === "agy" ? { fill: "#4775ee", stroke: "none" } : {})}
        />
      )}
    </svg>
  );
}
