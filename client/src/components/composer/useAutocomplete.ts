import { useEffect, useRef, useState, type RefObject } from "react";
import { listFiles } from "../../api/client";
import type { CommandView } from "../../api/types";
import { menuFor } from "../../logic/commands";
import { type Caps, allowedCommands } from "../../logic/engines";
import { slashToken } from "../../logic/keys";

export interface Ac {
  type: "slash" | "file";
  items: [string, string][];
  sel: number;
  from: number;
  mid?: boolean;
}

interface Deps {
  ta: RefObject<HTMLTextAreaElement | null>;
  threadId: number | null;
  topicId: number | null;
  shell: boolean;
  commands: CommandView[] | undefined;
  caps: Caps;
  value: string;
  setValue: (v: string, typed?: boolean) => void;
}

export function useAutocomplete({ ta, threadId, topicId, shell, commands, caps, value, setValue }: Deps) {
  const [ac, setAc] = useState<Ac | null>(null);
  const fileSeq = useRef(0);

  useEffect(() => {
    setAc(null);
  }, [threadId]);

  const updateAc = (v: string, caret: number) => {
    const tok = shell ? null : slashToken(v, caret);
    if (tok && (!tok.atStart || /^\/\S*$/.test(v))) {
      const items = menuFor(tok.query, allowedCommands(commands ?? [], caps)).map((c) => ["/" + c.name, c.desc] as [string, string]);
      setAc(items.length ? { type: "slash", items, sel: 0, from: tok.from, mid: !tok.atStart } : null);
      return;
    }
    const before = v.slice(0, caret);
    const m = /(^|\s)@(\S*)$/.exec(before);
    if (m && topicId !== null) {
      const from = before.length - m[2].length - 1;
      const seq = ++fileSeq.current;
      listFiles(topicId, m[2])
        .then((files) => {
          if (seq !== fileSeq.current) return;
          setAc(files.length ? { type: "file", items: files.map((f) => ["@" + f, ""] as [string, string]), sel: 0, from } : null);
        })
        .catch(() => setAc(null));
      return;
    }
    setAc(null);
  };

  const pick = (i: number) => {
    if (!ac) return;
    const it = ac.items[i];
    if (!it) return;
    if (ac.type === "slash" && ac.mid) {
      const pos = ta.current?.selectionStart ?? value.length;
      const head = value.slice(0, ac.from) + it[0] + " ";
      setValue(head + value.slice(pos));
      setTimeout(() => ta.current?.setSelectionRange(head.length, head.length), 0);
    } else if (ac.type === "slash") setValue(it[0] + " ");
    else {
      const pos = ta.current?.selectionStart ?? value.length;
      setValue(value.slice(0, ac.from) + it[0] + " " + value.slice(pos));
    }
    setAc(null);
    ta.current?.focus();
  };

  return { ac, setAc, updateAc, pick };
}
