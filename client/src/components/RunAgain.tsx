import { runAgain } from "../store/actions";
import { useStore } from "../store/store";
import { Btn } from "./Primitives";

export function RunAgain({ id, sudo }: { id: number; sudo: boolean }) {
  const busy = useStore((s) => {
    const item = s.items.find((i) => i.id === id);
    return !!item && !item.closed?.fail;
  });
  if (busy) return null;
  return (
    <Btn small data-act="runagain" title={sudo ? "asks your password first" : undefined} onClick={() => void runAgain(id)}>
      Run again
    </Btn>
  );
}
