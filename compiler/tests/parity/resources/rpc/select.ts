// Restrict measured calls to the original protocol surface. A replacement
// program in an upgrade can have an unrelated method on the same instance.
export function select(raw: string, catalog: string) {
  const [header, ...entries] = catalog.trimEnd().split("\n");
  if (!header.startsWith("guest,method,parameters,")) {
    throw Error("Wrong argument catalog");
  }
  const arities = new Map<string, number>();
  for (const row of entries) {
    const [guest, method, n] = row.split(",", 3);
    const key = guest + "." + method;
    if (arities.has(key) || !/^\d+$/.test(n)) {
      throw Error("Invalid catalog entry " + key);
    }
    arities.set(key, Number(n));
  }
  const kept: string[] = [], excluded: string[] = [], seen = new Set<string>();
  for (const row of raw.trimEnd().split("\n")) {
    const [guest, method, request, ...args] = row.split("\t");
    const key = guest + "." + method;
    if (seen.has(key) || !request) {
      throw Error("Invalid or duplicate input " + key);
    }
    seen.add(key);
    if (!arities.has(key)) {
      excluded.push(key);
      continue;
    }
    if (args.length !== arities.get(key)) {
      throw Error("Wrong argument count " + key);
    }
    kept.push(row);
  }
  if (!arities.size || kept.length !== arities.size) {
    throw Error("Missing input for a callable export");
  }
  return { text: kept.join("\n") + "\n", excluded };
}
