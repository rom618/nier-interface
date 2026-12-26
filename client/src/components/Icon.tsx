import type { ReactNode } from "react";
import type { RoadState } from "../api/types";

function Svg({ children, className }: { children: ReactNode; className?: string }) {
  return (
    <svg viewBox="0 0 24 24" className={className} aria-hidden="true">
      {children}
    </svg>
  );
}

export const IconSearch = () => (
  <Svg>
    <circle cx="11" cy="11" r="6.5" />
    <path d="M16 16l4 4" />
  </Svg>
);
export const IconChat = () => (
  <Svg>
    <path d="M5 5h14a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-8l-5 4v-4H5a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2z" />
  </Svg>
);
export const IconArrowRight = () => (
  <Svg>
    <path d="M5 12h14M13 6l6 6-6 6" />
  </Svg>
);
export const IconArrowDown = () => (
  <Svg>
    <path d="M12 5v14M6 13l6 6 6-6" />
  </Svg>
);
export const IconChevDown = () => (
  <Svg>
    <path d="M6 9l6 6 6-6" />
  </Svg>
);
export const IconCheck = ({ className }: { className?: string }) => (
  <Svg className={className}>
    <path d="M5 12l5 5 9-10" />
  </Svg>
);
export const IconFiles = () => (
  <Svg>
    <path d="M4 7a2 2 0 0 1 2-2h4l2 2h6a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2z" />
  </Svg>
);
export const IconStats = () => (
  <Svg>
    <path d="M5 20V10M12 20V4M19 20v-7" />
  </Svg>
);
export const IconGear = () => (
  <Svg>
    <circle cx="12" cy="12" r="3" />
    <path d="M10.3 2.6h3.4l.5 2.6 1.9.8 2.2-1.5 2.4 2.4-1.5 2.2.8 1.9 2.6.5v3.4l-2.6.5-.8 1.9 1.5 2.2-2.4 2.4-2.2-1.5-1.9.8-.5 2.6h-3.4l-.5-2.6-1.9-.8-2.2 1.5-2.4-2.4 1.5-2.2-.8-1.9-2.6-.5v-3.4l2.6-.5.8-1.9-1.5-2.2 2.4-2.4 2.2 1.5 1.9-.8z" />
  </Svg>
);
export const IconMore = () => (
  <Svg>
    <circle cx="5" cy="12" r="1.2" />
    <circle cx="12" cy="12" r="1.2" />
    <circle cx="19" cy="12" r="1.2" />
  </Svg>
);
export const IconTodo = () => (
  <Svg>
    <rect x="4" y="4" width="16" height="16" rx="4" />
    <path d="M8.5 12l2.5 2.5 4.5-5" />
  </Svg>
);
export const IconLeft = () => (
  <Svg>
    <path d="M15 5l-7 7 7 7" />
  </Svg>
);
export const IconRight = () => (
  <Svg>
    <path d="M9 5l7 7-7 7" />
  </Svg>
);
export const IconAttach = () => (
  <Svg>
    <path d="M20 11.5l-7.8 7.8a5 5 0 0 1-7.1-7.1l8.5-8.5a3.3 3.3 0 0 1 4.7 4.7l-8.5 8.5a1.7 1.7 0 0 1-2.4-2.4l7.8-7.8" />
  </Svg>
);
export const IconSend = () => (
  <Svg>
    <path d="M12 19V5M5 12l7-7 7 7" />
  </Svg>
);
export const IconAgent = () => (
  <Svg>
    <rect x="5" y="8" width="14" height="10" rx="3" />
    <path d="M12 4v4" />
  </Svg>
);

const kindPaths: Record<string, ReactNode> = {
  script: <path d="M4 7l5 5-5 5M12 18h8" />,
  question: (
    <>
      <circle cx="12" cy="12" r="8" />
      <path d="M9.5 9.5a2.5 2.5 0 114 2c-1 .7-1.5 1-1.5 2M12 16.5v.5" />
    </>
  ),
  permission: (
    <>
      <rect x="5" y="11" width="14" height="9" rx="2" />
      <path d="M8 11V8a4 4 0 018 0v3" />
    </>
  ),
  check: (
    <>
      <path d="M2 12s4-7 10-7 10 7 10 7-4 7-10 7S2 12 2 12z" />
      <circle cx="12" cy="12" r="3" />
    </>
  ),
  decision: <path d="M12 4v6M12 10l-6 9M12 10l6 9" />,
  later: <path d="M6 17h12l-1.5-2v-4a4.5 4.5 0 00-9 0v4L6 17zM10 20h4" />,
  proposal: <path d="M5 6h9M5 12h14M5 18h9M17 4l3 2-3 2" />,
};

export function KindIcon({ kind }: { kind: string }) {
  return <Svg>{kindPaths[kind] ?? kindPaths.later}</Svg>;
}
export const IconRefresh = () => (
  <Svg>
    <path d="M20 12a8 8 0 1 1-2.5-5.8M20 4v5h-5" />
  </Svg>
);
export const IconBook = () => (
  <Svg>
    <path d="M5 4h10a3 3 0 0 1 3 3v13H8a3 3 0 0 1-3-3zM5 17a3 3 0 0 1 3-3h10" />
  </Svg>
);
export const IconRoad = () => (
  <Svg>
    <path d="M3 9h6v6H3zM15 3h6v6h-6zM15 15h6v6h-6zM9 12h3V6h3M12 12v6h3" />
  </Svg>
);

const roadPaths: Record<RoadState, ReactNode> = {
  done: <path d="M2 6.5 5 9.5 10 3" />,
  lock: (
    <>
      <rect x="2" y="5.5" width="8" height="5" />
      <path d="M4 5.5V3.5a2 2 0 0 1 4 0v2" />
    </>
  ),
  gate: (
    <>
      <circle cx="6" cy="6" r="4.6" />
      <path d="M6 3.2V6l2 1.4" />
    </>
  ),
  run: <path d="M3.5 2 10 6 3.5 10z" />,
  you: <path d="M6 2v5M6 9v1.5" />,
  skip: <path d="M2.5 6h7" />,
  ready: <circle cx="6" cy="6" r="4" />,
};

export const RoadStateIcon = ({ state }: { state: RoadState }) => (
  <svg className="rsi" viewBox="0 0 12 12" aria-hidden="true">
    {roadPaths[state] ?? roadPaths.ready}
  </svg>
);
