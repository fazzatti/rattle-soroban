// Run only on a fresh, dedicated standalone Stellar Quickstart ledger.
// Set up the pairs there. All measured invocations remain unsigned simulations.
import {
  Account,
  Address,
  Asset,
  Contract,
  hash,
  Keypair,
  nativeToScVal,
  Networks,
  Operation,
  rpc,
  TransactionBuilder,
  xdr,
} from "npm:@stellar/stellar-sdk@17.5.0";
import { Buffer } from "node:buffer";
import { select } from "./select.ts";
const [src, out, port] = Deno.args;
if (Deno.args.length !== 3 || !/^[1-9][0-9]{3,4}$/.test(port)) {
  throw Error(
    "Expected parity directory, new output directory and localhost port",
  );
}
const origin = "http://127.0.0.1:" + port;
const url = origin + "/soroban/rpc";
const pass = Networks.STANDALONE;
const hashHex = (data: Uint8Array) => Buffer.from(hash(data)).toString("hex");
const read = (name: string) => Deno.readTextFileSync(src + "/" + name);
const write = (name: string, value: string) =>
  Deno.writeTextFileSync(out + "/" + name, value, { createNew: true });
const save = (file: string, data: unknown) =>
  write(file, JSON.stringify(data, null, 2) + "\n");
const add = (file: string, data: unknown) =>
  Deno.writeTextFileSync(out + "/" + file, JSON.stringify(data) + "\n", {
    append: true,
  });
const pause = (delay: number) => new Promise((r) => setTimeout(r, delay));
let serial = 0;
async function api(method: string, params: Record<string, unknown> = {}) {
  const id = ++serial;
  const r = await fetch(url, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ jsonrpc: "2.0", id, method, params }),
    signal: AbortSignal.timeout(20000),
    redirect: "error",
  });
  if (!r.ok) throw Error(method + " HTTP " + r.status);
  const body = await r.json();
  if (body.id !== id || !body.result || body.error) {
    throw Error(
      method + " " +
        JSON.stringify(body.error ?? "invalid RPC response").slice(0, 320),
    );
  }
  return body.result;
}
const network = await api("getNetwork"), version = await api("getVersionInfo");
if (network.passphrase !== pass || Number(network.protocolVersion) !== 30) {
  throw Error("Requires a local standalone protocol-30 network");
}
const server = new rpc.Server(url, { allowHttp: true });
const basenames = new Map<string, string>();
const pairs = read("pairs.tsv").trimEnd().split("\n").map((row) => {
  const [base, ...p] = row.split("\t");
  const name = base.replace(/^example_/, "");
  if (!/^\w+$/.test(base) || basenames.has(name) || p.length !== 2) {
    throw Error("unexpected guest " + base);
  }
  basenames.set(name, base);
  return [name, ...p].join("\t");
});
const checksums = new Map(
  read("sha256.txt").trimEnd().split("\n").map((row) => {
    const [h, p] = row.split(/\s+/);
    return [p, h] as const;
  }),
);
const selection = select(read("rpc-inputs.tsv"), read("arguments.csv"));
const fixtures = selection.text.trimEnd().split("\n").map((row) => {
  const [guest, method, request, ...args] = row.split("\t");
  if (
    !basenames.has(guest) || !/^\w+$/.test(method) || method.startsWith("__") ||
    !/^[0-9a-f]{64}$/.test(request)
  ) throw Error("invalid RPC input " + guest + "." + method);
  return {
    guest,
    method,
    request,
    args: args.map((arg) => xdr.ScVal.fromXdr(arg, "hex")),
  };
});
if (
  new Set(fixtures.map((x) => x.guest + "." + x.method)).size !==
    fixtures.length || !fixtures.length
) throw Error("empty or duplicate method selection");
type Program = { wasm: Uint8Array; path: string; code: string };
function load(path: string): Program {
  const wasm = Deno.readFileSync(src + "/" + path), code = hashHex(wasm);
  if (checksums.get(path) !== code) {
    throw Error(path + " failed the frozen SHA-256 check");
  }
  return { path, wasm, code };
}
const workload = [...basenames].map(([guest, base]) => {
  const rust = load(
      "rust/" + (base === guest ? "reference_" : "") + base + ".wasm",
    ),
    rattle = load("rattle/" + base + ".wasm");
  if (rust.code === rattle.code) {
    throw Error("same code supplied twice " + guest);
  }
  return { guest, rust, rattle };
});
Deno.mkdirSync(out);
save("network.json", {
  network,
  version,
  compiler: read("compiler.sha256").trim(),
  contracts: pairs.length,
  inputs: fixtures.length,
  excludedNonExports: selection.excluded,
  started: new Date().toISOString(),
});
write("pairs.tsv", pairs.join("\n") + "\n");
write("candidate-inputs.tsv", read("rpc-inputs.tsv"));
write("rpc-inputs.tsv", selection.text);
for (
  const file of ["arguments.csv", "sha256.txt", "build.json", "pairs.tsv"]
) write(file === "pairs.tsv" ? "source-pairs.tsv" : file, read(file));
console.log(
  "Planned",
  workload.length,
  "pairs and",
  fixtures.length,
  "methods",
);
function unsigned(account: Account, op: xdr.Operation, timeout = 0) {
  return new TransactionBuilder(
    new Account(account.accountId(), account.sequenceNumber()),
    { fee: "100", networkPassphrase: pass },
  ).addOperation(op).setTimeout(timeout).build();
}
const simulate = (transaction: string) =>
  api("simulateTransaction", { transaction });
async function fund() {
  const key = Keypair.random();
  const r = await fetch(origin + "/friendbot?addr=" + key.publicKey(), {
    redirect: "error",
    signal: AbortSignal.timeout(45000),
  });
  if (!r.ok) throw Error("Standalone Friendbot " + r.status);
  await r.text();
  for (let i = 0; i < 60; i++) {
    try {
      await server.getAccount(key.publicKey());
      return key;
    } catch {
      await pause(300);
    }
  }
  throw Error("Local source account not ingested");
}
async function install(key: Keypair, op: xdr.Operation) {
  const f = (op.body as any).value.hostFunction;
  if (
    ![
      "hostFunctionTypeUploadContractWasm",
      "hostFunctionTypeCreateContract",
      "hostFunctionTypeCreateContractV2",
    ].includes(f.type)
  ) throw Error("Only setup can be submitted");
  const source = await server.getAccount(key.publicKey());
  const draft = unsigned(source, op, 120);
  const preview = await simulate(draft.toXdr());
  if (preview.error || !preview.results?.[0]?.xdr || preview.restorePreamble) {
    throw Error("Setup simulation " + String(preview.error ?? "incomplete"));
  }
  const result = xdr.ScVal.fromXdr(preview.results[0].xdr, "base64");
  const tx = rpc.assembleTransaction(draft, preview).build();
  tx.sign(key);
  const signed = tx.toXdr();
  const sent = await api("sendTransaction", { transaction: signed });
  if (!["PENDING", "DUPLICATE"].includes(sent.status)) {
    throw Error(
      "Setup rejected: " + sent.status + " " + (sent.errorResultXdr ?? ""),
    );
  }
  for (let i = 0; i < 180; i++) {
    await pause(350);
    const status = await api("getTransaction", { hash: sent.hash });
    if (status.status === "SUCCESS") {
      return { hash: sent.hash, ledger: status.ledger, result };
    }
    if (status.status !== "NOT_FOUND") {
      throw Error("Setup " + sent.hash + " " + status.status);
    }
  }
  throw Error("No setup receipt " + sent.hash);
}
const keys: Keypair[] = [];
for (let i = 0; i < 5; i++) keys.push(await fund());
const user = new Address(keys[0].publicKey()).toScVal();
const manager = new Address(keys[1].publicKey()).toScVal();
const asset = Asset.native();
const nativeId = asset.contractId(pass);
const native = new Address(nativeId).toScVal();
const text = (s: string) => nativeToScVal(s, { type: "string" });
const init: Record<string, xdr.ScVal[]> = {
  counter: [user],
  membership: [user],
  policy: [user, manager],
  invoice: [user, native],
  pickup: [native],
  credits: [user, nativeToScVal(100000n, { type: "i128" })],
  collectible: [
    text("https://example.org/"),
    text("Collectible"),
    text("COL"),
    user,
  ],
  vault: [text("Local shares"), text("SHR"), native, xdr.ScVal.scvU32(2)],
  rwa: [text("Local units"), text("UNIT"), user, manager, manager, manager],
};
try {
  const receipt = await install(
    keys[0],
    Operation.createStellarAssetContract({ asset }),
  );
  if (Address.fromScVal(receipt.result).toString() !== nativeId) {
    throw Error("Unexpected asset id");
  }
  save("asset.json", {
    hash: receipt.hash,
    ledger: receipt.ledger,
    contract: nativeId,
  });
} catch (e) {
  // A Quickstart network can already have the native token contract.

  const key = new Contract(nativeId).getFootprint();
  const existing = await api("getLedgerEntries", {
    keys: [key.toXdr("base64")],
  });
  if (!existing.entries?.length) throw e;
  save("asset.json", { contract: nativeId, existing: true });
}
async function deploy(key: Keypair, guest: string, artifact: Program) {
  const upload = await install(
    key,
    Operation.uploadContractWasm({ wasm: artifact.wasm }),
  );
  const raw = hash(artifact.wasm);
  if (
    upload.result.type !== "scvBytes" ||
    upload.result.toXdr("hex") !== xdr.ScVal.scvBytes(raw).toXdr("hex")
  ) throw Error("Upload hash mismatch " + guest);
  const salt = hash("rattle-protocol-30:" + guest + ":" + artifact.code);
  const created = await install(
    key,
    Operation.createCustomContract({
      address: new Address(key.publicKey()),
      wasmHash: raw,
      salt,
      constructorArgs: init[guest] ?? [],
    }),
  );
  const id = Address.fromScVal(created.result).toString();
  const item = {
    id,
    code: artifact.code,
    file: artifact.path,
    upload: upload.hash,
    uploadLedger: upload.ledger,
    creation: created.hash,
    created: created.ledger,
  };
  add("deployments.jsonl", { guest, ...item });
  return item;
}
let done = 0;
async function pool(
  n: number,
  total: number,
  fn: (index: number, worker: number) => Promise<void>,
) {
  let next = 0;
  await Promise.all(Array.from({ length: n }, async (_, worker) => {
    while (next < total) {
      const index = next++;
      await fn(index, worker);
    }
  }));
}
const ids = new Map<string, any>();
await pool(keys.length, workload.length, async (index, lane) => {
  const { guest, rust, rattle } = workload[index];
  try {
    const key = keys[lane];
    const pair = index % 2 === 0
      ? {
        rust: await deploy(key, guest, rust),
        rattle: await deploy(key, guest, rattle),
      }
      : {
        rattle: await deploy(key, guest, rattle),
        rust: await deploy(key, guest, rust),
      };
    if (pair.rust.id === pair.rattle.id) throw Error("Duplicate address");
    ids.set(guest, pair);
    add("installed.jsonl", { guest, ...pair });
  } catch (e) {
    const reason = String(e).slice(0, 450);
    console.log("Setup omitted", guest, reason);
    ids.set(guest, { reason });
    add("installed.jsonl", { guest, reason });
    if (
      ids.size >= keys.length && [...ids.values()].every((row) => row.reason)
    ) throw Error("Initial setup failed on every worker");
  }
  if (++done % 10 === 0) console.log("Prepared", done, "/", workload.length);
});
const source = await server.getAccount(keys[0].publicKey());
save("simulator.json", {
  account: source.accountId(),
  sequence: source.sequenceNumber(),
});
if ([...ids.values()].every((v) => v.reason)) throw Error("No pairs deployed");
// Calls below only use simulateTransaction. The same unsigned source,
// sequence and time bounds apply to both. Keep all replies for audit.
let measured = 0;
await pool(2, fixtures.length, async (index) => {
  const { guest, method, request, args } = fixtures[index];
  const pair = ids.get(guest), base = { guest, method, request };
  if (pair?.reason || !pair) {
    add("responses.jsonl", {
      ...base,
      reason: pair?.reason ?? "no deployment",
      attempts: [],
    });
    return;
  }
  function draft(contract: string) {
    return unsigned(
      source,
      Operation.invokeContractFunction({ contract, function: method, args }),
    ).toXdr();
  }
  const rust = draft(pair.rust.id), rattle = draft(pair.rattle.id);
  const attempts = [];
  for (let i = 0; i < 4; i++) {
    try {
      const a = simulate(index % 2 ? rust : rattle),
        b = simulate(index % 2 ? rattle : rust);
      const [first, second] = await Promise.all([a, b]);
      const receipts = index % 2
        ? { rust: first, rattle: second }
        : { rust: second, rattle: first };
      attempts.push(receipts);
      if (receipts.rust.latestLedger === receipts.rattle.latestLedger) break;
    } catch (e) {
      attempts.push({ error: String(e).slice(0, 280) });
      await pause(400);
    }
  }
  add("responses.jsonl", { ...base, envelopes: { rust, rattle }, attempts });
  if (++measured % 100 === 0) {
    console.log("Simulated", measured, "/", fixtures.length);
  }
});
save("finished.json", {
  measured,
  completed: new Date().toISOString(),
  health: await api("getHealth"),
});
console.log("Saved", measured, "paired requests to", out);
