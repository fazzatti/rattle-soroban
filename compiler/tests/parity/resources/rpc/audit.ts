// Reproduce the paired measurements offline from unmodified RPC replies.
import { createHash } from "node:crypto";
import { isDeepStrictEqual } from "node:util";
import {
  Account,
  Networks,
  Operation,
  TransactionBuilder,
  xdr,
} from "npm:@stellar/stellar-sdk@17.5.0";
import { decode } from "./decode.ts";
import { controlled } from "./control.ts";
import { select } from "./select.ts";
const [out] = Deno.args;
const read = (file: string) => Deno.readTextFileSync(out + "/" + file);
const json = (file: string) => JSON.parse(read(file));
const records = (file: string) =>
  read(file).trimEnd().split("\n").map((line) => JSON.parse(line));
const info = json("network.json"), source = json("simulator.json");
const metered = info.meterSource === "stellar-rpc-preflight-v1";
if (
  ("meterSource" in info && !metered) || (metered &&
    (info.version?.version !== "30.0.1-rattle-metrics" ||
      info.stockVersion?.version !== "30.0.1" ||
      info.version?.commitHash !== "6b6ec60c8bde5a93984b6290065d3882d384b25d" ||
      info.stockVersion?.commitHash !== info.version.commitHash ||
      info.version?.captiveCoreVersion !==
        info.stockVersion?.captiveCoreVersion))
) {
  throw Error("Unexpected simulation meter provenance");
}
if (
  info.network.passphrase !== Networks.STANDALONE ||
  Number(info.network.protocolVersion) !== 30
) throw Error("Unexpected network");
const headers = new Set<number>();
if (metered) {
  const finished = json("finished.json");
  if (
    info.client !== "stellar-colibri 1.0.0" ||
    finished.pairs !== info.contracts || finished.methods !== info.inputs ||
    finished.submittedInvocations !== 0
  ) throw Error("Incomplete Colibri simulation capture");
  for (const { stock, preflight } of json("ledgers.json")) {
    const { sequence, headerXdr, hash } = stock;
    const entry = xdr.LedgerHeaderHistoryEntry.fromXdr(headerXdr, "base64");
    if (
      !isDeepStrictEqual(stock, preflight) || headers.has(sequence) ||
      entry.toXdr("base64") !== headerXdr ||
      entry.header.ledgerVersion !== 30 ||
      entry.header.ledgerSeq !== sequence || entry.hash.toXdr("hex") !== hash ||
      createHash("sha256").update(entry.header.toXdr()).digest("hex") !== hash
    ) throw Error("Invalid common ledger header " + sequence);
    headers.add(sequence);
  }
}
const selection = select(read("candidate-inputs.tsv"), read("arguments.csv"));
if (
  selection.text !== read("rpc-inputs.tsv") ||
  JSON.stringify(selection.excluded) !== JSON.stringify(info.excludedNonExports)
) throw Error("Modified method selection");
const installed = new Map<string, any>(
  records("installed.jsonl").map((x) => [x.guest, x]),
);
const sums = new Map(
  read("sha256.txt").trimEnd().split("\n").map((line) => {
    const [sum, path] = line.split(/\s+/);
    return [path, sum] as const;
  }),
);
const inputs = new Map(
  read("rpc-inputs.tsv").trimEnd().split("\n").map((line) => {
    const [guest, method, request, ...args] = line.split("\t");
    return [guest + "." + method + "." + request, args] as const;
  }),
);
const recordsByMethod = records("responses.jsonl");
if (
  recordsByMethod.length !== inputs.size || inputs.size !== info.inputs ||
  installed.size !== info.contracts
) throw Error("Incomplete capture");
const statuses: Record<string, number> = {};
function check(record: any) {
  const { guest, method, request, attempts, envelopes } = record,
    base = { guest, method, request };
  const key = guest + "." + method + "." + request;
  const params = inputs.get(key);
  if (!params || !inputs.delete(key)) {
    throw Error("Missing/repeated input " + key);
  }
  const pair = installed.get(guest);
  if (!pair) throw Error("Missing deployment row " + key);
  if (pair.reason) return { ...base, status: "setup", reason: pair.reason };
  if (pair.rust.id === pair.rattle.id || pair.rust.code === pair.rattle.code) {
    throw Error("Identical deployments");
  }
  for (const side of ["rust", "rattle"]) {
    const { id, file, code } = pair[side];
    const baseName = sums.has("rattle/example_" + guest + ".wasm")
      ? "example_" + guest
      : guest;
    const expected = side + "/" +
      (side === "rust" && baseName === guest ? "reference_" : "") + baseName +
      ".wasm";
    if (file !== expected || !code || sums.get(file) !== code) {
      throw Error(key + " incorrect code binding");
    }
    const op = Operation.invokeContractFunction({
      contract: id,
      function: method,
      args: params.map((arg) => xdr.ScVal.fromXdr(arg, "hex")),
    });
    const tx = new TransactionBuilder(
      new Account(source.account, source.sequence),
      { networkPassphrase: Networks.STANDALONE, fee: "100" },
    ).addOperation(op).setTimeout(0).build();
    if (tx.toXdr() !== envelopes[side]) {
      throw Error(key + " mismatched envelope");
    }
  }
  const selected = attempts.find((a: any) =>
    a.rust && a.rattle && a.rust.latestLedger === a.rattle.latestLedger
  );
  if (!selected) {
    return {
      ...base,
      status: attempts.some((a: any) => a.rust && a.rattle)
        ? "ledger"
        : "transport",
      reason: attempts.at(-1)?.error ?? "no same-ledger pair",
    };
  }
  const ledger = Number(selected.rust.latestLedger);
  if (
    !Number.isSafeInteger(ledger) ||
    ledger < Math.max(pair.rust.created, pair.rattle.created)
  ) throw Error("Invalid ledger");
  const { rust, rattle } = selected;
  if (metered) {
    if (!headers.has(ledger)) throw Error("Unconfirmed ledger for " + key);
    for (const side of ["rust", "rattle"]) {
      const original = selected.stock?.[side];
      if (
        !original || original.latestLedger !== ledger ||
        "preflightMetrics" in original
      ) {
        throw Error("Missing stock control on the same ledger for " + key);
      }
      if (
        original.error !== selected[side].error ||
        (original.error && !isDeepStrictEqual(original, selected[side]))
      ) {
        return {
          ...base,
          status: "controlMismatch",
          ledger,
          reason: side + " error response differs",
        };
      }
    }
  } else if ("preflightMetrics" in rust || "preflightMetrics" in rattle) {
    throw Error("Unmarked preflight counters");
  }
  if (rust.error || rattle.error) {
    const status = rust.error === rattle.error
      ? "error"
      : rust.error && rattle.error
      ? "differentErrors"
      : "oneFailure";
    return {
      ...base,
      status,
      ledger,
      reason: JSON.stringify([rust.error, rattle.error]).slice(0, 460),
    };
  }
  try {
    const read = (side: "rust" | "rattle") =>
      metered
        ? controlled(
          selected[side],
          selected.stock[side],
          pair[side].id,
          pair[side].code,
          info.memoryLimitBytes,
        )
        : decode(selected[side], pair[side].id, pair[side].code);
    const rustData = read("rust");
    const rattleData = read("rattle");
    if (!rustData || !rattleData) {
      return {
        ...base,
        status: "controlMismatch",
        ledger,
        reason: "stock result or resources differ",
      };
    }
    if (rustData.outcome !== rattleData.outcome) {
      const index = Array.from(rustData.outcome).findIndex((v, i) =>
        v !== rattleData.outcome[i]
      );
      const start = Math.max(0, index - 50);
      return {
        ...base,
        status: "different",
        ledger,
        reason: [rustData, rattleData].map((x) =>
          x.outcome.slice(start, start + 115)
        ).join(" / "),
      };
    }
    return {
      ...base,
      status: "matched",
      ledger,
      rust: rustData.metrics,
      rattle: rattleData.metrics,
    };
  } catch (e) {
    if (metered) throw Error(key + " " + String(e));
    return {
      ...base,
      status: "invalid",
      ledger,
      reason: String(e).slice(0, 290),
    };
  }
}
const lines = recordsByMethod.map(check).sort((a, b) =>
  (a.guest + "." + a.method).localeCompare(b.guest + "." + b.method)
);
for (const row of lines) statuses[row.status] = (statuses[row.status] || 0) + 1;
Deno.writeTextFileSync(
  out + "/results.jsonl",
  lines.map((x) => JSON.stringify(x)).join("\n") + "\n",
);
console.log("Network outcomes", statuses);
