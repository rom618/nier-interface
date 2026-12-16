import { useRef, type ClipboardEvent, type DragEvent, type MouseEvent, type RefObject } from "react";
import { clipboardImages, insertAt, mentionWithLabels } from "../../logic/attach";
import { addPaste, collapses, labelAt, pasteLabel, showPaste } from "../../logic/paste";
import { toast, uploadAttachments } from "../../store/actions";
import { getState, set } from "../../store/store";
import { loadLabels, loadPastes, saveLabels, savePastes } from "./useDraft";

interface Deps {
  ta: RefObject<HTMLTextAreaElement | null>;
  threadId: number | null;
  topicId: number | null;
  shell: boolean;
  value: string;
  setValue: (v: string, typed?: boolean) => void;
}

export function useAttachments({ ta, threadId, topicId, shell, value, setValue }: Deps) {
  const fileIn = useRef<HTMLInputElement>(null);

  const attach = async (files: File[]) => {
    if (topicId === null || !files.length) return;
    const box = ta.current;
    const pos = box?.selectionStart ?? value.length;
    const saved = await uploadAttachments(topicId, files);
    if (!saved.length) return;
    if (getState().shell) set({ shell: false });
    const cur0 = box?.value ?? value;
    const m = mentionWithLabels(saved, cur0, loadLabels(threadId));
    saveLabels(threadId, m.labels);
    const next = insertAt(cur0, Math.min(pos, cur0.length), m.text);
    setValue(next.value);
    setTimeout(() => {
      ta.current?.focus();
      ta.current?.setSelectionRange(next.caret, next.caret);
    }, 0);
  };

  const pickFiles = (input: HTMLInputElement) => {
    const files = Array.from(input.files ?? []);
    input.value = "";
    void attach(files);
  };

  const onClick = (e: MouseEvent<HTMLTextAreaElement>) => {
    const box = e.currentTarget;
    if (box.selectionStart !== box.selectionEnd) return;
    const pastes = loadPastes(threadId);
    const label = labelAt(box.value, box.selectionStart, pastes);
    if (label) setValue(showPaste(box.value, label, pastes), true);
  };

  const onPaste = (e: ClipboardEvent<HTMLTextAreaElement>) => {
    const files = Array.from(e.clipboardData.files);
    if (files.length) {
      e.preventDefault();
      void attach(files);
      return;
    }
    if (e.clipboardData.types.includes("text/plain")) {
      const text = e.clipboardData.getData("text/plain");
      if (shell || !collapses(text)) return;
      e.preventDefault();
      const box = e.currentTarget;
      const pastes = loadPastes(threadId);
      const label = pasteLabel(text, box.value, pastes);
      savePastes(threadId, addPaste(pastes, label, text));
      const start = box.selectionStart;
      const rest = box.value.slice(0, start) + box.value.slice(box.selectionEnd);
      const next = insertAt(rest, start, label);
      setValue(next.value, true);
      setTimeout(() => ta.current?.setSelectionRange(next.caret, next.caret), 0);
      return;
    }
    e.preventDefault();
    navigator.clipboard
      .read()
      .then(clipboardImages)
      .then(attach, (err: unknown) => toast(`Paste: ${err instanceof Error ? err.message : "clipboard not readable"}`));
  };

  const onDragOver = (e: DragEvent<HTMLTextAreaElement>) => {
    if (e.dataTransfer.types.includes("Files")) e.preventDefault();
  };

  const onDrop = (e: DragEvent<HTMLTextAreaElement>) => {
    const files = Array.from(e.dataTransfer.files);
    if (!files.length) return;
    e.preventDefault();
    void attach(files);
  };

  return { fileIn, pickFiles, onClick, onPaste, onDragOver, onDrop };
}
