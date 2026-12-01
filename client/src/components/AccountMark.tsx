import { accountIndex, accountInitials } from "../logic/accounts";
import { useStore } from "../store/store";

export function AccountMark({ name }: { name: string | null | undefined }) {
  const usage = useStore((s) => s.usage);
  if (!name) return null;
  return (
    <span className="acct" data-acct={accountIndex(usage, name)} title={`Served by ${name}`} aria-label={`Account ${name}`}>
      {accountInitials(name)}
    </span>
  );
}
