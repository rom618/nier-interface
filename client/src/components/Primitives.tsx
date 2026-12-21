import { type ButtonHTMLAttributes, type ReactNode, useEffect, useLayoutEffect, useRef, useState } from "react";
import { clipOf, flipsUp } from "../logic/menuFlip";
import type { Mark } from "../logic/threads";

export function Ind({ mark, bg = 0 }: { mark: Mark | "ok" | "fail"; bg?: number }) {
  const quiet = bg > 0 && mark !== "working";
  return (
    <span className={`ind${quiet && mark !== "none" ? " two" : ""}`}>
      {mark === "needs" && <i className="dot" />}
      {mark === "working" && <i className="spin" />}
      {mark === "turn" && <i className="dot new" />}
      {quiet && <i className="spin bg" title={`${bg} sub-agent${bg === 1 ? "" : "s"} or command${bg === 1 ? "" : "s"} still running in the background`} />}
      {mark === "ok" && <span className="okc">{"\u2713"}</span>}
      {mark === "fail" && <span className="bad">{"\u2715"}</span>}
    </span>
  );
}

type BtnProps = ButtonHTMLAttributes<HTMLButtonElement> & {
  variant?: "primary" | "ghost" | "plain";
  small?: boolean;
  selected?: boolean;
  loading?: boolean;
};

export function Btn({ variant = "plain", small, selected, loading, className, children, disabled, ...rest }: BtnProps) {
  const cls = ["btn", variant === "plain" ? "" : variant, small ? "sm" : "", selected ? "sel" : "", className ?? ""]
    .filter(Boolean)
    .join(" ");
  return (
    <button type="button" className={cls} disabled={disabled || loading} aria-busy={loading || undefined} {...rest}>
      {loading && <i className="spin" />}
      {children}
    </button>
  );
}

export function LinkBtn({ className, ...rest }: ButtonHTMLAttributes<HTMLButtonElement>) {
  return <button type="button" className={`lnk ${className ?? ""}`} {...rest} />;
}

export function IconBtn({ className, ...rest }: ButtonHTMLAttributes<HTMLButtonElement>) {
  return <button type="button" className={`icon ${className ?? ""}`} {...rest} />;
}

export function Chip({ className, pressed, children, ...rest }: ButtonHTMLAttributes<HTMLButtonElement> & { pressed?: boolean }) {
  return (
    <button type="button" className={`chip2 ${className ?? ""}`} aria-pressed={pressed} {...rest}>
      {children}
    </button>
  );
}

export function Chev({ open }: { open?: boolean }) {
  return <i className={`chev${open ? " open" : ""}`} />;
}

export function useDismiss(open: boolean, close: () => void) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) close();
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") close();
    };
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey);
    };
  }, [open, close]);
  return ref;
}

export function MenuWrap({
  trigger,
  children,
  menuClass = "",
  onOpen,
  hidden,
  id,
}: {
  trigger: (p: { open: boolean; toggle: () => void }) => ReactNode;
  children: (close: () => void) => ReactNode;
  menuClass?: string;
  onOpen?: () => void;
  hidden?: boolean;
  id?: string;
}) {
  const [open, setOpen] = useState(false);
  const [up, setUp] = useState(false);
  const close = () => setOpen(false);
  const ref = useDismiss(open, close);
  const menuRef = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (!open) return setUp(false);
    const menu = menuRef.current;
    const wrap = ref.current;
    if (!menu || !wrap) return;
    setUp(flipsUp(wrap.getBoundingClientRect(), clipOf(wrap), menu.getBoundingClientRect().height));
  }, [open]);
  return (
    <div className="mw" id={id} ref={ref} hidden={hidden}>
      {trigger({
        open,
        toggle: () => {
          if (!open) onOpen?.();
          setOpen(!open);
        },
      })}
      {open && (
        <div ref={menuRef} className={`menu ${menuClass}${up ? " up" : ""}`} role="menu">
          {children(close)}
        </div>
      )}
    </div>
  );
}

export function Modal({ id, onClose, children, className }: { id: string; onClose: () => void; children: ReactNode; className?: string }) {
  return (
    <div
      className={`modal ${className ?? ""}`}
      id={id}
      role="dialog"
      aria-modal="true"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      {children}
    </div>
  );
}

export function Empty({ children }: { children: ReactNode }) {
  return <div className="swg">{children}</div>;
}

export function useNow(interval = 500): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), interval);
    return () => clearInterval(t);
  }, [interval]);
  return now;
}

export function useMobile(): boolean {
  const q = "(max-width:767px)";
  const [m, setM] = useState(() => window.matchMedia(q).matches);
  useEffect(() => {
    const mq = window.matchMedia(q);
    const on = () => setM(mq.matches);
    mq.addEventListener("change", on);
    return () => mq.removeEventListener("change", on);
  }, []);
  return m;
}
