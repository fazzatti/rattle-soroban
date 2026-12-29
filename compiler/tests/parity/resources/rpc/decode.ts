import { StrKey, xdr } from "npm:@stellar/stellar-sdk@17.5.0";

function requireThat(condition: unknown, message: string): asserts condition {
  if (!condition) throw new Error(`simulateTransaction: ${message}`);
}

function count(value: unknown, field: string): number {
  const n = typeof value === "string" && /^\d+$/.test(value)
    ? Number(value)
    : value;
  requireThat(
    typeof n === "number" && Number.isSafeInteger(n) && n >= 0,
    `invalid ${field}`,
  );
  return n;
}

function list(value: unknown, field: string): unknown[] | undefined {
  if (value == null) return undefined;
  requireThat(Array.isArray(value), `invalid ${field}`);
  return value;
}

function unpack<T extends xdr.XdrValue>(
  value: unknown,
  read: (s: string) => T,
): T {
  requireThat(typeof value === "string" && value.length, "missing XDR");
  const item = read(value);
  requireThat(item.toXdr("base64") === value, "noncanonical XDR");
  return item;
}

function hex(bytes: Uint8Array): string {
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}

// Visit only decoded XDR wire fields. In particular, an SCBytes or SCString
// containing the guest's address or Wasm digest remains user-visible data.
function normalizer(
  id: string,
  hash: string,
  auth?: xdr.SorobanAuthorizationEntry[],
) {
  // Bind a generated nonce to the position of its authorization. Keep the
  // relationship with its ledger key even if the RPC sorts keys by nonce.
  const nonces = new Map<bigint, number>();
  auth?.forEach(({ credentials: c }, i) => {
    if (c.type === "sorobanCredentialsSourceAccount") return;
    const address = c.type === "sorobanCredentialsAddress"
      ? c.address
      : c.type === "sorobanCredentialsAddressV2"
      ? c.addressV2
      : c.addressWithDelegates.addressCredentials;
    if (!nonces.has(address.nonce)) nonces.set(address.nonce, i);
  });
  function visit(v: unknown, key = "", parent = ""): unknown {
    if (v instanceof Uint8Array) {
      const bytes = hex(v);
      if (key === "contractId" && bytes === id) return "$guest";
      if (
        (key === "wasmHash" || (key === "hash" && parent === "contractCode")) &&
        bytes === hash
      ) {
        return "$wasm";
      }
      return "bytes:" + bytes;
    }
    if (v instanceof xdr.XdrString) return "string:" + hex(v.bytes);
    if (typeof v === "bigint") {
      if (
        key === "nonce" &&
        ["address", "addressV2", "addressCredentials", "nonceKey"].includes(
          parent,
        ) && nonces.has(v)
      ) {
        return "authNonce:" + nonces.get(v);
      }
      return "integer:" + v;
    }
    if (Array.isArray(v)) return v.map((item) => visit(item));
    if (v === null || typeof v !== "object") return v;
    return Object.fromEntries(
      Object.entries(v).map(([name, field]) => [name, visit(field, name, key)]),
    );
  }
  return (item: xdr.XdrValue) => visit(item.toXdrObject());
}

function isInstance(key: xdr.LedgerKey, id: string): boolean {
  if (key.type !== "contractData") return false;
  const d = key.contractData;
  return d.key.type === "scvLedgerKeyContractInstance" &&
    d.durability.name === "persistent" &&
    d.contract.type === "scAddressTypeContract" &&
    hex(d.contract.contractId.value) === id;
}

// Only the modification ledger is installation metadata. Retain the entire
// storage value, durability, executable, sponsorship and any other extensions.
function stateEntry(
  raw: unknown,
  key: xdr.LedgerKey,
  normalize: ReturnType<typeof normalizer>,
  originalCode?: string,
) {
  if (raw == null) return null;
  const { data, ext } = unpack(
    raw,
    (s) => xdr.LedgerEntry.fromXdr(s, "base64"),
  );
  requireThat(
    data.type === key.type,
    "state entry type disagrees with its key",
  );
  if (data.type === "contractData" && key.type === "contractData") {
    const d = data.contractData, k = key.contractData;
    requireThat(
      d.contract.equals(k.contract) && d.key.equals(k.key) &&
        d.durability.name === k.durability.name,
      "state contract data key mismatch",
    );
    if (originalCode !== undefined) {
      requireThat(
        d.val.type === "scvContractInstance",
        "invalid original contract instance",
      );
      const executable = d.val.instance.executable;
      requireThat(
        executable.type === "contractExecutableWasm" &&
          hex(executable.wasmHash.value) === originalCode,
        "original instance code hash mismatch",
      );
    }
  }
  if (data.type === "contractCode" && key.type === "contractCode") {
    requireThat(
      data.contractCode.hash.equals(key.contractCode.hash),
      "state code key mismatch",
    );
  }
  return { data: normalize(data), ext: normalize(ext) };
}

/** Decode the raw JSON-RPC result of one invokeHostFunction simulation. */
export function decode(
  reply: any,
  own: string,
  code: string,
): { metrics: Record<string, number>; outcome: string } {
  requireThat(
    reply && typeof reply === "object" && !Array.isArray(reply),
    "invalid result",
  );
  requireThat(reply.error == null, `RPC error ${reply.error}`);
  requireThat(reply.restorePreamble == null, "restoration required");
  requireThat(
    count(reply.latestLedger, "latestLedger") > 0,
    "missing latest ledger",
  );
  requireThat(
    Array.isArray(reply.results) && reply.results.length === 1 &&
      reply.results[0] && reply.results[0].error == null,
    "expected one successful invoke result",
  );
  requireThat(
    StrKey.isValidContract(own) && typeof code === "string" &&
      /^[0-9a-f]{64}$/i.test(code),
    "invalid guest identity",
  );
  const id = hex(StrKey.decodeContract(own)), hash = code.toLowerCase();
  const tx = unpack(
    reply.transactionData,
    (s) => xdr.SorobanTransactionData.fromXdr(s, "base64"),
  );
  requireThat(tx.resourceFee >= 0n, "invalid resource fee");
  requireThat(
    tx.ext.type !== "resourceExt" ||
      !tx.ext.resourceExt.archivedSorobanEntries.length,
    "archived entries in footprint",
  );
  const { instructions, diskReadBytes, writeBytes, footprint } = tx.resources;
  const keys = [...footprint.readOnly, ...footprint.readWrite];
  requireThat(
    keys.some((k) => isInstance(k, id)),
    "expected instance missing from footprint",
  );
  requireThat(
    keys.some((k) =>
      k.type === "contractCode" && hex(k.contractCode.hash.value) === hash
    ),
    "expected code missing from footprint",
  );
  requireThat(
    new Set(keys.map((k) => k.toXdr("base64"))).size === keys.length,
    "duplicate footprint key",
  );
  const metrics: Record<string, number> = {
    instructions,
    minResourceFee: count(reply.minResourceFee, "minResourceFee"),
    diskReadBytes,
    writeBytes,
    readOnly: footprint.readOnly.length,
    readWrite: footprint.readWrite.length,
  };
  // Some RPC versions return cost. The transaction instruction budget and
  // disk byte counts alone say nothing about actual CPU or memory use.
  requireThat(
    reply.cost == null ||
      (typeof reply.cost === "object" && !Array.isArray(reply.cost)),
    "invalid cost",
  );
  if (reply.cost?.cpuInsns != null) {
    metrics.cpuInsns = count(reply.cost.cpuInsns, "cost.cpuInsns");
  }
  const memory = reply.cost?.memBytes ?? reply.cost?.memoryBytes ??
    reply.memoryBytes ?? reply.memBytes;
  if (memory != null) metrics.memoryBytes = count(memory, "memoryBytes");

  const result = reply.results[0];
  const returned = unpack(result.xdr, (s) => xdr.ScVal.fromXdr(s, "base64"));
  requireThat(returned.type !== "scvError", "invocation returned an error");
  const auth = list(result.auth, "auth")?.map((v) =>
    unpack(v, (s) => xdr.SorobanAuthorizationEntry.fromXdr(s, "base64"))
  );
  if (auth) metrics.auth = auth.length;
  const normalize = normalizer(id, hash, auth);
  const sortedKeys = (entries: xdr.LedgerKey[]) =>
    entries.map((k) => JSON.stringify(normalize(k))).sort();

  const events: unknown[] = [];
  const coreFields = new Set<string>();
  const rawEvents = list(reply.events, "events");
  if (rawEvents) {
    metrics.contractEvents =
      metrics.systemEvents =
      metrics.diagnosticEvents =
        0;
    for (const raw of rawEvents) {
      const event = unpack(
        raw,
        (s) => xdr.DiagnosticEvent.fromXdr(s, "base64"),
      );
      const kind = event.event.type.name;
      if (kind === "diagnostic") {
        metrics.diagnosticEvents++;
        // Only recognize unsigned, contract-less Stellar Core diagnostics.
        // Never substitute local instrumentation or a charged byte count.
        const { topics, data } = event.event.body.v0;
        if (
          event.event.contractId === null && event.inSuccessfulContractCall &&
          topics.length === 2 && topics[0].type === "scvSymbol" &&
          topics[0].sym.toString() === "core_metrics" &&
          topics[1].type === "scvSymbol"
        ) {
          const label = topics[1].sym.toStringStrict();
          requireThat(
            data.type === "scvU64" && /^[a-z0-9_]+$/.test(label) &&
              !coreFields.has(label),
            "invalid Core metric",
          );
          coreFields.add(label);
          const field = label === "mem_byte"
            ? "memoryBytes"
            : label === "cpu_insn"
            ? "cpuInsns"
            : "core." + label;
          const amount = count(data.u64.toString(), label);
          requireThat(
            !(field in metrics) || metrics[field] === amount,
            "inconsistent " + field,
          );
          metrics[field] = amount;
        }
        continue;
      }
      // Preserve ordering and success flags even for a failed nested call.
      // Its rolled-back events do not count as committed emissions.
      events.push(normalize(event));
      if (event.inSuccessfulContractCall) {
        if (kind === "contract") metrics.contractEvents++;
        else metrics.systemEvents++;
      }
    }
  }

  const seen = new Set<string>();
  const changes = list(reply.stateChanges, "stateChanges")?.map((raw) => {
    requireThat(raw && typeof raw === "object", "invalid state change");
    const change = raw as Record<string, unknown>;
    const type = change.type;
    requireThat(
      (typeof type === "number" && Number.isSafeInteger(type) && type >= 0) ||
        (typeof type === "string" &&
          ["created", "updated", "deleted"].includes(type)),
      "invalid state change type",
    );
    const key = unpack(change.key, (s) => xdr.LedgerKey.fromXdr(s, "base64"));
    const token = key.toXdr("base64");
    requireThat(!seen.has(token), "duplicate state change");
    seen.add(token);
    // If a prior instance is included, also verify the association. A valid
    // upgrade may have a different hash in its post-invocation state.
    const before = stateEntry(
      change.before,
      key,
      normalize,
      isInstance(key, id) ? hash : undefined,
    );
    const after = stateEntry(change.after, key, normalize);
    requireThat(before || after, "empty state change");
    if (typeof type === "string") {
      requireThat(
        type === (!before ? "created" : !after ? "deleted" : "updated"),
        "state change type mismatch",
      );
    }
    return JSON.stringify({ key: normalize(key), type, before, after });
  }).sort();
  if (changes) metrics.stateChanges = changes.length;
  const outcome = JSON.stringify({
    returned: normalize(returned),
    readOnly: sortedKeys(footprint.readOnly),
    readWrite: sortedKeys(footprint.readWrite),
    auth: auth?.map(normalize),
    events,
    stateChanges: changes,
  });
  return { metrics, outcome };
}
