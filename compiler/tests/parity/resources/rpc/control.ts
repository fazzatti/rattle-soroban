import { isDeepStrictEqual } from "node:util";
import { xdr } from "npm:@stellar/stellar-sdk@17.5.0";
import { decode } from "./decode.ts";

// Recording a fresh address authorization produces a new nonce on each
// simulation. Accept only one unsigned recording with a matching temporary
// write and a matching creation. Compare everything else, including the
// position of each key, the full invocation tree and all diagnostic events.
function recording(reply: any) {
  const [result] = reply.results;
  if (result.auth?.length !== 1 || !reply.stateChanges) return;
  const entry = xdr.SorobanAuthorizationEntry.fromXdr(result.auth[0], "base64");
  const c = entry.credentials;
  if (
    c.type !== "sorobanCredentialsAddress" ||
    c.address.signatureExpirationLedger !== 0 ||
    c.address.signature.type !== "scvVoid"
  ) return;
  const key = xdr.LedgerKey.contractData(
    new xdr.LedgerKeyContractData({
      contract: c.address.address,
      durability: xdr.ContractDataDurability.temporary,
      key: xdr.ScVal.scvLedgerKeyNonce(
        new xdr.ScNonceKey({ nonce: c.address.nonce }),
      ),
    }),
  );
  const tx = xdr.SorobanTransactionData.fromXdr(
    reply.transactionData,
    "base64",
  );
  const writes = tx.resources.footprint.readWrite;
  const i = writes.findIndex((k) => k.equals(key));
  const j = reply.stateChanges.findIndex((v: any) =>
    v.key === key.toXdr("base64")
  );
  if (i < 0 || j < 0) return;
  const change = reply.stateChanges[j];
  if (change.type !== "created" || change.before !== null) return;
  // decode() already checked that the after-image has this exact ledger key,
  // and that both sets of keys are unique. Work on fresh wire objects only.
  const post = xdr.LedgerEntry.fromXdr(change.after, "base64").toXdrObject();
  const budget = tx.toXdrObject(), auth = entry.toXdrObject();
  const write = budget.resources.footprint.readWrite[i];
  if (!("address" in auth.credentials)) return;
  auth.credentials.address.nonce = 0n;
  for (const data of [write, post.data]) {
    if (!("contractData" in data) || !("nonceKey" in data.contractData.key)) {
      return;
    }
    data.contractData.key.nonceKey.nonce = 0n;
  }
  const stateChanges = reply.stateChanges.slice();
  stateChanges[j] = { ...change, key: "$recording", after: post };
  return {
    ...reply,
    transactionData: budget,
    stateChanges,
    results: [{ ...result, auth: [auth] }],
  };
}

function equivalent(reply: any, stock: any) {
  const { preflightMetrics: _, ...original } = reply;
  if (isDeepStrictEqual(original, stock)) return true;
  const a = recording(original);
  return a !== undefined && isDeepStrictEqual(a, recording(stock));
}

// The extension changes the wire format only. Both servers must produce
// the same underlying successful simulation for this exact envelope.
export function controlled(
  reply: any,
  stock: any,
  own: string,
  code: string,
  memoryLimit: number,
) {
  const m = reply?.preflightMetrics;
  const counter = (s: unknown, bound: number) => {
    if (
      typeof s !== "string" || !/^\d+$/.test(s) ||
      !Number.isSafeInteger(bound) || bound < 1 || bound > 0xffff_ffff ||
      !Number.isSafeInteger(Number(s)) || Number(s) > bound
    ) {
      throw Error("invalid simulation meter or limit");
    }
    return Number(s);
  };
  if (
    !m || typeof m !== "object" || Object.keys(m).length !== 2 ||
    !stock || "preflightMetrics" in stock ||
    reply.latestLedger !== stock.latestLedger
  ) {
    throw Error("missing same-ledger stock control or invalid extension");
  }
  const primary = decode(reply, own, code);
  const reference = decode(stock, own, code);
  if (
    "memoryBytes" in primary.metrics || "cpuInsns" in primary.metrics ||
    "memoryBytes" in reference.metrics || "cpuInsns" in reference.metrics
  ) {
    throw Error("ambiguous counter source");
  }
  const cpuInsns = counter(m.cpuInstructions, primary.metrics.instructions);
  const memoryBytes = counter(m.memoryBytes, memoryLimit);
  if (
    !equivalent(reply, stock) ||
    primary.outcome !== reference.outcome ||
    JSON.stringify(primary.metrics) !== JSON.stringify(reference.metrics)
  ) {
    return null;
  }
  return {
    ...primary,
    metrics: { ...primary.metrics, cpuInsns, memoryBytes },
  };
}
