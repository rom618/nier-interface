import { Md } from "./Md";

export function PlanPage({ source }: { source: string }) {
  return (
    <div className="planbody" data-testid="plan">
      <Md source={source} />
    </div>
  );
}
